//! Specimens concern (DES-002 · entomology ✅ Phase-B scope).
//!
//! `_specimen` → `:Specimen:Entomology` + the cross-graph fan-out:
//! - `(:Specimen)-[:FROM_COLLECTION]->(:CollectionEvent)`
//! - `(:Specimen)-[:PREPARED_BY]->(:Agent)`  (Person|Group from People)
//! - `(:Specimen)-[:DEPOSITED_AT]->(:Organization)`  (reuses + extends the
//!   shared `:Organization` deduped from `_personnel.Institution`; new
//!   `Deposited` values create new orgs via the same normalised legacyRef
//!   `org|<lower(trim)>`)
//! - `(:Specimen)-[:HAS_NOTE]->(:Note:Entomology)` from `_specimennotes`
//! - `(:Specimen)-[:CITED_IN]->(:Reference)` for the 1 deferred
//!   `_referencelinks` `TableNumber=1` row (the rest is `Determinations`)
//!
//! Per DES-002 the *current* determination is folded into the `:Determination`
//! history (Determinations slice), not stored on `:Specimen` — so `SpeciesCode`
//! and `DeterminedBy/DateDetermined` are **not** projected here; they become
//! the most-recent `:Determination` event node next slice.

use super::lookup::LookupRegistry;
use super::personnel_lookup::PersonnelLookup;
use super::sink::{cypher, Sink};
use super::source::{cell, cell_i64, Source};
use super::users::DATASET_OWNER_USER_ID;
use anyhow::Result;
use mysql_async::Row;
use ulid::Ulid;

pub async fn project(src: &Source, neo: &Sink, registry: &LookupRegistry) -> Result<()> {
    ensure_constraints(neo).await?;
    // Reset only the Specimen subgraph (Specimen + Note); CITED_IN /
    // FROM_COLLECTION / PREPARED_BY / DEPOSITED_AT / HAS_NOTE die with the
    // node deletes.
    neo.run(cypher("MATCH (s:Specimen) DETACH DELETE s"))
        .await?;
    neo.run(cypher("MATCH (n:Note) DETACH DELETE n")).await?;

    let personnel = PersonnelLookup::load(src).await?;

    // --- _specimen → :Specimen:Entomology + outbound edges.
    let mut n = 0i64;
    let mut skipped = 0i64;
    let mut attempted_from = 0i64;
    let mut attempted_prep = 0i64;
    let mut attempted_dep = 0i64;
    for row in src.rows("SELECT * FROM `_specimen`").await? {
        // DES-002.001: `_specimen.SpecimenCode` (the museum catalogue number,
        // e.g. BTCINS0010620) becomes the researcher-control `specimenCode` and
        // the MERGE key. Legacy provenance fields dropped.
        let Some(specimen_code) = cell(&row, "SpecimenCode") else {
            skipped += 1;
            tracing::warn!("skipping _specimen row with missing SpecimenCode");
            continue;
        };
        let extra = legacy_extra(
            &row,
            &[
                "AuxiliaryFields",
                "SpecimenCustom1",
                "SpecimenCustom2",
                "CollectMethod",
                "CollectMethodNumber",
                "NumberImages",
            ],
        );

        neo.run(
            cypher(
                "MERGE (s:Specimen {specimenCode:$code})
                 ON CREATE SET s.specimenId=$sid, s.createdAt=datetime(),
                               s.createdBy=$by
                 SET s:Entomology,
                     s.abundance=$abund, s.medium=$medium, s.storage=$storage,
                     s.typeStatus=$type, s.stageSex=$stage,
                     s.datePrepared=$dprep, s.datePrepFlag=$fprep,
                     s.legacyExtra=$extra,
                     s.updatedAt=datetime(), s.updatedBy=$by",
            )
            .param("code", specimen_code.clone())
            .param("sid", Ulid::new().to_string())
            .param("by", DATASET_OWNER_USER_ID)
            .param("abund", cell(&row, "Abundance").unwrap_or_default())
            .param("medium", cell(&row, "Medium").unwrap_or_default())
            .param("storage", cell(&row, "Storage").unwrap_or_default())
            .param("type", cell(&row, "TypeStatus").unwrap_or_default())
            .param("stage", cell(&row, "StageSex").unwrap_or_default())
            .param("dprep", cell(&row, "DatePrepared").unwrap_or_default())
            .param("fprep", cell(&row, "DatePrepFlag").unwrap_or_default())
            .param("extra", extra),
        )
        .await?;
        n += 1;

        // FROM_COLLECTION — by collectionCode (the researcher-control code on
        // :CollectionEvent, same string as _specimen.CollectionCode).
        if let Some(cc) = cell(&row, "CollectionCode") {
            neo.run(
                cypher(
                    "MATCH (s:Specimen {specimenCode:$s})
                     MATCH (c:CollectionEvent {collectionCode:$c})
                     MERGE (s)-[:FROM_COLLECTION]->(c)",
                )
                .param("s", specimen_code.clone())
                .param("c", cc),
            )
            .await?;
            attempted_from += 1;
        }

        // PREPARED_BY (Person|Group from People) — agent matched by agentCode
        // (which is personCode or groupCode; uniform on the :Agent umbrella).
        if let Some(raw) = cell(&row, "PreparedBy") {
            if let Some(agent_code) = personnel.resolve(&raw) {
                neo.run(
                    cypher(
                        "MATCH (s:Specimen {specimenCode:$s})
                         MATCH (a:Agent {agentCode:$a})
                         MERGE (s)-[:PREPARED_BY]->(a)",
                    )
                    .param("s", specimen_code.clone())
                    .param("a", agent_code),
                )
                .await?;
                attempted_prep += 1;
            }
        }

        // DEPOSITED_AT (Organization) — dedupes via slugify with People.
        // Same slug → same `:Organization` (preserves Phase-B dedup behaviour).
        if let Some(inst) = cell(&row, "Deposited") {
            let org_code = slugify(&inst);
            if !org_code.is_empty() {
                // Upsert org in case this is a new one not seen via _personnel.Institution.
                neo.run(
                    cypher(
                        "MERGE (o:Organization {organizationCode:$code})
                         ON CREATE SET o.orgId=$id, o.createdAt=datetime(),
                                       o.createdBy=$by
                         SET o.name=coalesce(o.name,$name),
                             o.updatedAt=datetime(), o.updatedBy=$by",
                    )
                    .param("code", org_code.clone())
                    .param("id", Ulid::new().to_string())
                    .param("by", DATASET_OWNER_USER_ID)
                    .param("name", inst.trim()),
                )
                .await?;
                neo.run(
                    cypher(
                        "MATCH (s:Specimen {specimenCode:$s})
                         MATCH (o:Organization {organizationCode:$o})
                         MERGE (s)-[:DEPOSITED_AT]->(o)",
                    )
                    .param("s", specimen_code.clone())
                    .param("o", org_code),
                )
                .await?;
                attempted_dep += 1;
            }
        }
    }
    tracing::info!(n_specimens = n, skipped, "projected _specimen");

    // --- _specimennotes → :Note:Entomology + HAS_NOTE.
    // Notes are non-top entities (no researcher-control code per DES-002.001).
    // Idempotency comes from DETACH DELETE above, so CREATE rather than MERGE.
    // Cross-MATCH is by Specimen's specimenCode + the freshly-minted noteId.
    let mut n_notes = 0i64;
    for row in src.rows("SELECT * FROM `_specimennotes`").await? {
        let Some(_id) = cell_i64(&row, "id") else {
            continue;
        };
        let Some(sc) = cell(&row, "SpecimenCode") else {
            continue;
        };
        let note_id = Ulid::new().to_string();
        neo.run(
            cypher(
                "CREATE (n:Note:Entomology {
                    noteId:$nid, createdAt:datetime(), createdBy:$etl,
                    text:$text, date:$date, by:$by,
                    updatedAt:datetime(), updatedBy:$etl
                 })",
            )
            .param("nid", note_id.clone())
            .param("etl", DATASET_OWNER_USER_ID)
            .param("text", cell(&row, "NoteText").unwrap_or_default())
            .param("date", cell(&row, "NoteDate").unwrap_or_default())
            .param("by", cell(&row, "NoteBy").unwrap_or_default()),
        )
        .await?;
        neo.run(
            cypher(
                "MATCH (s:Specimen {specimenCode:$s}) MATCH (n:Note {noteId:$n})
                 MERGE (s)-[:HAS_NOTE]->(n)",
            )
            .param("s", sc)
            .param("n", note_id),
        )
        .await?;
        n_notes += 1;
    }

    // --- T=1 specimen citations (deferred from References slice).
    // F0-02: :Reference is keyed on `referenceId` (no more legacyRef).
    // Resolve via the LookupRegistry that References populated.
    let mut spec_cit = 0i64;
    let mut dangling_ref = 0i64;
    for row in src
        .rows("SELECT ReferenceNo, RecordCode FROM `_referencelinks` WHERE TableNumber=1")
        .await?
    {
        let Some(rno) = cell_i64(&row, "ReferenceNo") else {
            continue;
        };
        let Some(sp) = cell(&row, "RecordCode") else {
            continue;
        };
        let Some(ref_id) = registry.references.get(&rno).cloned() else {
            dangling_ref += 1;
            continue;
        };
        neo.run(
            cypher(
                "MATCH (s:Specimen {specimenCode:$s}) MATCH (r:Reference {referenceId:$r})
                 MERGE (s)-[:CITED_IN]->(r)",
            )
            .param("s", sp)
            .param("r", ref_id),
        )
        .await?;
        spec_cit += 1;
    }
    if dangling_ref > 0 {
        tracing::warn!(
            dangling_ref,
            "T=1 specimen citations pointed at unknown ReferenceNo"
        );
    }

    // Post-pass: actual edge counts + dangling deltas.
    let g_from = neo
        .scalar_i64("MATCH ()-[r:FROM_COLLECTION]->() RETURN count(r) AS c", "c")
        .await?;
    let g_prep = neo
        .scalar_i64("MATCH ()-[r:PREPARED_BY]->() RETURN count(r) AS c", "c")
        .await?;
    let g_dep = neo
        .scalar_i64("MATCH ()-[r:DEPOSITED_AT]->() RETURN count(r) AS c", "c")
        .await?;
    let g_has_note = neo
        .scalar_i64("MATCH ()-[r:HAS_NOTE]->() RETURN count(r) AS c", "c")
        .await?;
    let g_spec_cit = neo
        .scalar_i64(
            "MATCH (s:Specimen)-[r:CITED_IN]->() RETURN count(r) AS c",
            "c",
        )
        .await?;
    tracing::info!(
        from_collection_wired = g_from,
        from_collection_dangling = attempted_from - g_from,
        prepared_by_wired = g_prep,
        prepared_by_dangling = attempted_prep - g_prep,
        deposited_at_wired = g_dep,
        deposited_at_dangling = attempted_dep - g_dep,
        "specimen edges"
    );
    tracing::info!(
        notes_attempted = n_notes,
        has_note_wired = g_has_note,
        specimen_citations_attempted = spec_cit,
        specimen_citations_wired = g_spec_cit,
        "specimen notes + citations"
    );

    validate(src, neo).await
}

fn legacy_extra(row: &Row, keep: &[&str]) -> String {
    let mut map = serde_json::Map::new();
    for k in keep {
        if let Some(v) = cell(row, k) {
            map.insert((*k).to_string(), serde_json::Value::String(v));
        } else if let Some(v) = cell_i64(row, k) {
            map.insert((*k).to_string(), serde_json::Value::Number(v.into()));
        }
    }
    if map.is_empty() {
        String::new()
    } else {
        serde_json::Value::Object(map).to_string()
    }
}

async fn ensure_constraints(neo: &Sink) -> Result<()> {
    // DES-002.001: business-key uniqueness moves to researcher codes.
    // Notes have no researcher code (non-top entity); only the surrogate id
    // is constrained.
    for stmt in [
        "CREATE CONSTRAINT specimen_code IF NOT EXISTS FOR (s:Specimen) REQUIRE s.specimenCode IS UNIQUE",
        "CREATE CONSTRAINT specimen_id IF NOT EXISTS FOR (s:Specimen) REQUIRE s.specimenId IS UNIQUE",
        "CREATE CONSTRAINT note_id IF NOT EXISTS FOR (n:Note) REQUIRE n.noteId IS UNIQUE",
    ] {
        neo.run(cypher(stmt)).await?;
    }
    Ok(())
}

/// Lowercase, ASCII-folded slug used to dedup `:Organization` from
/// `_specimen.Deposited` — same algorithm as `people.rs::slugify` so the
/// `organizationCode` matches across the two ingest paths.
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

async fn validate(src: &Source, neo: &Sink) -> Result<()> {
    let src_n = src.count("_specimen").await?;
    let src_notes = src.count("_specimennotes").await?;
    let g_total = neo
        .scalar_i64("MATCH (s:Specimen) RETURN count(s) AS c", "c")
        .await?;
    let g_ent = neo
        .scalar_i64("MATCH (s:Specimen:Entomology) RETURN count(s) AS c", "c")
        .await?;
    let g_notes = neo
        .scalar_i64("MATCH (n:Note:Entomology) RETURN count(n) AS c", "c")
        .await?;
    tracing::info!(
        source = src_n,
        graph = g_total,
        ent_labeled = g_ent,
        "specimen count"
    );
    tracing::info!(source = src_notes, graph = g_notes, "specimen-note count");
    if g_total != src_n || g_ent != g_total {
        anyhow::bail!("specimens validation FAILED (count or :Entomology label missing)");
    }
    if g_notes != src_notes {
        anyhow::bail!("specimen-notes validation FAILED (count mismatch)");
    }
    tracing::info!("specimens validation: PASS");
    Ok(())
}
