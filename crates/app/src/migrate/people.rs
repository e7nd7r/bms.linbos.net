//! People / Agents concern (DES-002 · core ✅).
//!
//! Splits the overloaded legacy `_personnel` (PK `ShortName`, `_Group` flag for
//! teams) into distinct `:Person` and `:Group` nodes, folds `_Authors`
//! (photographers) into `:Person`, builds `(:Group)-[:HAS_MEMBER]->(:Person)`
//! from `_group_personnel`, and dedupes `:Organization` from
//! `_personnel.Institution` with `(:Person)-[:AFFILIATED_WITH]->(:Organization)`.
//! All `:Person` and `:Group` nodes carry the `:Agent` umbrella label
//! (`:Organization` does not — DES-002 People concern).
//!
//! Per cross-cutting principle 7, these are **core** entities — generic,
//! unprefixed (`:Person`, `:Group`, `:Organization`, `:Agent`).
//!
//! Per DM-Q4: **no ETL fuzzy-merge**. Deterministic dedup only (exact
//! normalized Institution match for `:Organization`); cross-population
//! merge (e.g. photographers ↔ personnel persons by name) is left to a
//! post-migration reviewable enrichment.
//!
//! Auth (`_Users`, `AuthItem*`) is not migrated (DES-002 non-goal).
//!
//! Staging is rebuilt deterministically each run (`DETACH DELETE` the People
//! subgraph). The Taxonomy subgraph is untouched.

use super::sink::{cypher, Sink};
use super::source::{cell, cell_i64, Source};
use super::users::DATASET_OWNER_USER_ID;
use anyhow::Result;
use mysql_async::Row;
use std::collections::HashMap;
use ulid::Ulid;

pub async fn project(src: &Source, neo: &Sink) -> Result<()> {
    ensure_constraints(neo).await?;
    // Reset only the People subgraph (Taxonomy is untouched).
    neo.run(cypher(
        "MATCH (n) WHERE n:Person OR n:Group OR n:Organization DETACH DELETE n",
    ))
    .await?;

    // DES-002.001: maps go from `_personnel.id` (numeric) → personCode/groupCode
    // (the new researcher-control code, which IS `_personnel.ShortName`).
    // Used to resolve `_group_personnel.GroupId/PersonId` to the right node.
    let mut id_to_code: HashMap<i64, String> = HashMap::new();
    let mut shortname_to_code: HashMap<String, String> = HashMap::new();

    // --- _personnel → :Person | :Group, plus :Organization + AFFILIATED_WITH.
    let mut n_persons = 0i64;
    let mut n_groups = 0i64;
    let mut skipped_no_shortname = 0i64;
    for row in src.rows("SELECT * FROM `_personnel`").await? {
        let Some(short) = cell(&row, "ShortName") else {
            skipped_no_shortname += 1;
            tracing::warn!(id = ?cell_i64(&row, "id"), "skipping _personnel row with missing ShortName");
            continue;
        };
        let id = cell_i64(&row, "id");
        let is_group = cell_i64(&row, "_Group").unwrap_or(0) != 0;

        // ShortName IS the new personCode / groupCode (DES-002.001 rename).
        let code = short.clone();
        if let Some(i) = id {
            id_to_code.insert(i, code.clone());
        }
        shortname_to_code.insert(short.clone(), code.clone());

        let first = cell(&row, "FirstName").unwrap_or_default();
        let last = cell(&row, "LastName").unwrap_or_default();
        let title = cell(&row, "Title").unwrap_or_default();
        let full = best_name(&first, &last, &title, &short);

        let extra = legacy_extra(
            &row,
            &["Notes", "Project", "Activated", "PersonnelRecChangedBy"],
        );

        if is_group {
            upsert_group(neo, &code, &full, &extra).await?;
            n_groups += 1;
        } else {
            upsert_person(
                neo,
                &code,
                &full,
                &first,
                &last,
                &title,
                &cell(&row, "Internet").unwrap_or_default(),
                &compose_address(&row),
                &cell(&row, "Country").unwrap_or_default(),
                &cell(&row, "VoicePhone1").unwrap_or_default(),
                &extra,
            )
            .await?;
            n_persons += 1;
        }

        // :Organization is deduped from EVERY personnel row's Institution
        // (orgs exist independent of who's affiliated). AFFILIATED_WITH is
        // person→org only, per DES-002.
        // `:Organization` has no legacy ShortName field, so DES-002.001's
        // `organizationCode` is synthesised from the institution name via
        // slugify — same normalization as the pre-existing dedup key.
        if let Some(inst) = cell(&row, "Institution") {
            let org_code = slugify(&inst);
            if org_code.is_empty() {
                tracing::warn!(institution = inst, "empty slug — skipping org upsert");
            } else {
                upsert_org(
                    neo,
                    &org_code,
                    &inst,
                    &cell(&row, "Country").unwrap_or_default(),
                )
                .await?;
                if !is_group {
                    neo.run(
                        cypher(
                            "MATCH (p:Person {personCode:$pcode})
                             MATCH (o:Organization {organizationCode:$ocode})
                             MERGE (p)-[:AFFILIATED_WITH]->(o)",
                        )
                        .param("pcode", code.clone())
                        .param("ocode", org_code),
                    )
                    .await?;
                }
            }
        }
    }
    tracing::info!(
        persons = n_persons,
        groups = n_groups,
        skipped_no_shortname,
        "projected _personnel"
    );

    // --- _Authors (photographers) → :Person (folded in; DM-Q4 dedup deferred).
    // _Authors has no ShortName equivalent — personCode is synthesised as
    // "author-<legacyId>". Collision with a `_personnel.ShortName = "author-N"`
    // is theoretical but vanishingly unlikely in practice.
    let mut n_authors = 0i64;
    for row in src.rows("SELECT id, name FROM `_Authors`").await? {
        let Some(id) = cell_i64(&row, "id") else {
            continue;
        };
        let name = cell(&row, "name").unwrap_or_default();
        let person_code = format!("author-{id}");
        upsert_person(neo, &person_code, &name, "", "", "", "", "", "", "", "").await?;
        n_authors += 1;
    }
    tracing::info!(authors = n_authors, "projected _Authors → :Person");

    // --- _group_personnel → (:Group)-[:HAS_MEMBER {memberNumber}]->(:Person).
    let mut edges = 0i64;
    let mut dangling = 0i64;
    for row in src
        .rows("SELECT MemberNumber, GroupId, PersonId FROM `_group_personnel`")
        .await?
    {
        let mnum = cell_i64(&row, "MemberNumber").unwrap_or(0);
        let gid = cell_i64(&row, "GroupId");
        let pid = cell_i64(&row, "PersonId");
        let group_code = resolve(gid, &row, "GroupId", &id_to_code, &shortname_to_code);
        let person_code = resolve(pid, &row, "PersonId", &id_to_code, &shortname_to_code);
        match (group_code, person_code) {
            (Some(g), Some(p)) => {
                neo.run(
                    cypher(
                        "MATCH (g:Group {groupCode:$g}) MATCH (p:Person {personCode:$p})
                         MERGE (g)-[r:HAS_MEMBER]->(p) SET r.memberNumber=$m",
                    )
                    .param("g", g)
                    .param("p", p)
                    .param("m", mnum),
                )
                .await?;
                edges += 1;
            }
            _ => dangling += 1,
        }
    }
    tracing::info!(edges, dangling, "projected _group_personnel → HAS_MEMBER");

    validate(src, neo).await
}

fn resolve(
    id: Option<i64>,
    row: &Row,
    col: &str,
    id_map: &HashMap<i64, String>,
    name_map: &HashMap<String, String>,
) -> Option<String> {
    if let Some(i) = id {
        if let Some(r) = id_map.get(&i) {
            return Some(r.clone());
        }
    }
    // Fallback: some legacy data may use ShortName-as-string in id columns.
    cell(row, col).and_then(|s| name_map.get(&s).cloned())
}

fn best_name(first: &str, last: &str, title: &str, short: &str) -> String {
    let full = format!("{first} {last}").trim().to_string();
    if !full.is_empty() {
        full
    } else if !title.is_empty() {
        title.to_string()
    } else {
        short.to_string()
    }
}

fn compose_address(row: &Row) -> String {
    [
        "Address1",
        "Address2",
        "Address3",
        "City",
        "StateProvZip",
        "Country",
    ]
    .iter()
    .filter_map(|c| cell(row, c))
    .collect::<Vec<_>>()
    .join(", ")
}

fn legacy_extra(row: &Row, keep: &[&str]) -> String {
    let mut map = serde_json::Map::new();
    for k in keep {
        if let Some(v) = cell(row, k) {
            map.insert((*k).to_string(), serde_json::Value::String(v));
        }
    }
    if map.is_empty() {
        String::new()
    } else {
        serde_json::Value::Object(map).to_string()
    }
}

#[allow(clippy::too_many_arguments)]
async fn upsert_person(
    neo: &Sink,
    person_code: &str,
    full: &str,
    first: &str,
    last: &str,
    title: &str,
    email: &str,
    address: &str,
    country: &str,
    phone: &str,
    extra: &str,
) -> Result<()> {
    // `agentCode` is denormalised to enable label-agnostic `:Agent` MATCHes
    // from cross-cutting edges (was previously served by `legacyRef`).
    let q = cypher(
        "MERGE (p:Person {personCode:$code})
         ON CREATE SET p.personId=$id, p.createdAt=datetime(),
                       p.createdBy=$by
         SET p:Agent, p.agentCode=$code,
             p.fullName=$full, p.firstName=$first, p.lastName=$last,
             p.title=$title, p.email=$email, p.address=$addr,
             p.country=$country, p.phone=$phone, p.legacyExtra=$extra,
             p.updatedAt=datetime(), p.updatedBy=$by",
    )
    .param("code", person_code)
    .param("id", Ulid::new().to_string())
    .param("by", DATASET_OWNER_USER_ID)
    .param("full", full)
    .param("first", first)
    .param("last", last)
    .param("title", title)
    .param("email", email)
    .param("addr", address)
    .param("country", country)
    .param("phone", phone)
    .param("extra", extra);
    neo.run(q).await
}

async fn upsert_group(neo: &Sink, group_code: &str, name: &str, extra: &str) -> Result<()> {
    let q = cypher(
        "MERGE (g:Group {groupCode:$code})
         ON CREATE SET g.groupId=$id, g.createdAt=datetime(),
                       g.createdBy=$by
         SET g:Agent, g.agentCode=$code,
             g.name=$name, g.legacyExtra=$extra,
             g.updatedAt=datetime(), g.updatedBy=$by",
    )
    .param("code", group_code)
    .param("id", Ulid::new().to_string())
    .param("by", DATASET_OWNER_USER_ID)
    .param("name", name)
    .param("extra", extra);
    neo.run(q).await
}

async fn upsert_org(neo: &Sink, org_code: &str, name: &str, country: &str) -> Result<()> {
    let q = cypher(
        "MERGE (o:Organization {organizationCode:$code})
         ON CREATE SET o.orgId=$id, o.createdAt=datetime(),
                       o.createdBy=$by
         SET o.name=$name, o.country=$country,
             o.updatedAt=datetime(), o.updatedBy=$by",
    )
    .param("code", org_code)
    .param("id", Ulid::new().to_string())
    .param("by", DATASET_OWNER_USER_ID)
    .param("name", name.trim())
    .param("country", country);
    neo.run(q).await
}

/// Lowercase, ASCII-folded slug. Used to derive `organizationCode` from a
/// free-form institution name. Preserves the same dedup behaviour as the
/// pre-DES-002.001 `org|<lowercase>` MERGE key.
fn slugify(s: &str) -> String {
    let lower = s.trim().to_lowercase();
    let mut out = String::with_capacity(lower.len());
    let mut prev_dash = false;
    for c in lower.chars() {
        if c.is_alphanumeric() {
            out.push(c);
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

async fn ensure_constraints(neo: &Sink) -> Result<()> {
    // DES-002.001: business-key uniqueness now anchored on researcher-control
    // codes. Surrogate-id constraints stay.
    for stmt in [
        "CREATE CONSTRAINT person_code IF NOT EXISTS FOR (p:Person) REQUIRE p.personCode IS UNIQUE",
        "CREATE CONSTRAINT person_id IF NOT EXISTS FOR (p:Person) REQUIRE p.personId IS UNIQUE",
        "CREATE CONSTRAINT group_code IF NOT EXISTS FOR (g:Group) REQUIRE g.groupCode IS UNIQUE",
        "CREATE CONSTRAINT group_id IF NOT EXISTS FOR (g:Group) REQUIRE g.groupId IS UNIQUE",
        "CREATE CONSTRAINT agent_code IF NOT EXISTS FOR (a:Agent) REQUIRE a.agentCode IS UNIQUE",
        "CREATE CONSTRAINT org_code IF NOT EXISTS FOR (o:Organization) REQUIRE o.organizationCode IS UNIQUE",
        "CREATE CONSTRAINT org_id IF NOT EXISTS FOR (o:Organization) REQUIRE o.orgId IS UNIQUE",
    ] {
        neo.run(cypher(stmt)).await?;
    }
    Ok(())
}

async fn validate(src: &Source, neo: &Sink) -> Result<()> {
    let mut ok = true;
    let mut fail = |cond: bool, msg: &str| {
        if !cond {
            ok = false;
            tracing::error!("validation: {msg}");
        }
    };

    // Source counts use the same predicate as the ETL ingests — rows with a
    // usable ShortName. Dropped rows are warned at projection time.
    let with_short = "TRIM(COALESCE(ShortName,'')) <> ''";
    let src_persons = src
        .scalar_i64(&format!(
            "SELECT COUNT(*) FROM `_personnel` WHERE COALESCE(_Group,0)=0 AND {with_short}"
        ))
        .await?;
    let src_groups = src
        .scalar_i64(&format!(
            "SELECT COUNT(*) FROM `_personnel` WHERE COALESCE(_Group,0)<>0 AND {with_short}"
        ))
        .await?;
    let src_authors = src.count("_Authors").await?;
    let src_orgs = src
        .scalar_i64(
            "SELECT COUNT(DISTINCT LOWER(TRIM(Institution))) FROM `_personnel`
             WHERE Institution IS NOT NULL AND TRIM(Institution)<>''",
        )
        .await?;

    let g_persons = neo
        .scalar_i64("MATCH (p:Person) RETURN count(p) AS c", "c")
        .await?;
    let g_groups = neo
        .scalar_i64("MATCH (g:Group) RETURN count(g) AS c", "c")
        .await?;
    let g_orgs = neo
        .scalar_i64("MATCH (o:Organization) RETURN count(o) AS c", "c")
        .await?;
    let g_agents = neo
        .scalar_i64("MATCH (a:Agent) RETURN count(a) AS c", "c")
        .await?;
    let org_with_agent = neo
        .scalar_i64(
            "MATCH (o:Organization) WHERE o:Agent RETURN count(o) AS c",
            "c",
        )
        .await?;
    let mems = neo
        .scalar_i64("MATCH ()-[r:HAS_MEMBER]->() RETURN count(r) AS c", "c")
        .await?;
    let affils = neo
        .scalar_i64("MATCH ()-[r:AFFILIATED_WITH]->() RETURN count(r) AS c", "c")
        .await?;

    tracing::info!(
        source = src_persons + src_authors,
        graph = g_persons,
        "person count"
    );
    tracing::info!(source = src_groups, graph = g_groups, "group count");
    tracing::info!(source = src_orgs, graph = g_orgs, "org count");
    tracing::info!(
        agents = g_agents,
        has_member = mems,
        affiliated = affils,
        "totals"
    );

    fail(
        g_persons == src_persons + src_authors,
        "person count mismatch",
    );
    fail(g_groups == src_groups, "group count mismatch");
    fail(g_orgs == src_orgs, "organization count mismatch");
    fail(
        g_agents == g_persons + g_groups,
        ":Agent must label every Person+Group only",
    );
    fail(org_with_agent == 0, ":Organization must NOT carry :Agent");

    if ok {
        tracing::info!("people validation: PASS");
        Ok(())
    } else {
        anyhow::bail!("people validation FAILED — see errors above");
    }
}
