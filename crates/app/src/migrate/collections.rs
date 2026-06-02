//! Collections concern (DES-002 · entomology ✅ Phase-B scope).
//!
//! `_collection` → `:CollectionEvent:Entomology` + `(:CollectionEvent)
//! -[:AT_LOCALITY]->(:Locality:Entomology)` + `(:CollectionEvent)
//! -[:COLLECTED_BY]->(:Agent)`. Un-orphans the Locality island built by F2-06
//! and lights up the first cross-graph role edge from entomology back to
//! People (Agent = Person|Group umbrella).
//!
//! `_collection.HostSpcmCode` (host/parasite association) is **deferred** —
//! it points at another `_specimen` row; capturing the host edge means
//! `:Specimen` exists, so the host-edge wiring lives with the Specimens
//! slice if/when host coverage is in scope.
//!
//! Domain-namespaced per principle 7. Deterministic staging rebuild of only
//! `:CollectionEvent` nodes (existing :Locality:Entomology and :Agent are
//! untouched; their edges die with the node deletes).

use super::personnel_lookup::PersonnelLookup;
use super::sink::{cypher, Sink};
use super::source::{cell, cell_i64, Source};
use super::users::DATASET_OWNER_USER_ID;
use anyhow::Result;
use mysql_async::Row;
use ulid::Ulid;

pub async fn project(src: &Source, neo: &Sink) -> Result<()> {
    ensure_constraints(neo).await?;
    neo.run(cypher("MATCH (c:CollectionEvent) DETACH DELETE c"))
        .await?;

    let personnel = PersonnelLookup::load(src).await?;

    let mut n = 0i64;
    let mut skipped = 0i64;
    let mut at_loc_attempted = 0i64;
    let mut by_agent_attempted = 0i64;
    let mut by_agent_dangling_resolve = 0i64;

    for row in src.rows("SELECT * FROM `_collection`").await? {
        // DES-002.001: `_collection.CollectionCode` is the researcher-control
        // `collectionCode` and the new MERGE key. Legacy provenance dropped.
        let Some(collection_code) = cell(&row, "CollectionCode") else {
            skipped += 1;
            tracing::warn!("skipping _collection row with missing CollectionCode");
            continue;
        };

        let extra = legacy_extra(&row, &["AuxiliaryFields", "HostSpcmCode", "NumberImages"]);

        let q = cypher(
            "MERGE (c:CollectionEvent {collectionCode:$code})
             ON CREATE SET c.collectionId=$cid, c.createdAt=datetime(),
                           c.createdBy=$by
             SET c:Entomology,
                 c.dateCollected=$d1, c.dateCollEnd=$d2,
                 c.dateCollFlag=$f1, c.dateCollEndFlag=$f2,
                 c.site=$site, c.method=$method, c.source=$source,
                 c.xCoordinate=$x, c.yCoordinate=$y, c.xyAccuracy=$xy,
                 c.legacyExtra=$extra,
                 c.updatedAt=datetime(), c.updatedBy=$by",
        )
        .param("code", collection_code.clone())
        .param("cid", Ulid::new().to_string())
        .param("by", DATASET_OWNER_USER_ID)
        .param("d1", cell(&row, "DateCollected").unwrap_or_default())
        .param("d2", cell(&row, "DateCollEnd").unwrap_or_default())
        .param("f1", cell(&row, "DateCollFlag").unwrap_or_default())
        .param("f2", cell(&row, "DateCollEndFlag").unwrap_or_default())
        .param("site", cell(&row, "Site").unwrap_or_default())
        .param("method", cell(&row, "_Method").unwrap_or_default())
        .param("source", cell(&row, "_Source").unwrap_or_default())
        .param("x", cell(&row, "XCoordinate").unwrap_or_default())
        .param("y", cell(&row, "YCoordinate").unwrap_or_default())
        .param("xy", cell(&row, "XYAccuracy").unwrap_or_default())
        .param("extra", extra);
        neo.run(q).await?;
        n += 1;

        // (:CollectionEvent)-[:AT_LOCALITY]->(:Locality:Entomology)
        if let Some(loc_code) = cell(&row, "LocalityCode") {
            neo.run(
                cypher(
                    "MATCH (c:CollectionEvent {collectionCode:$c})
                     MATCH (l:Locality:Entomology {localityCode:$l})
                     MERGE (c)-[:AT_LOCALITY]->(l)",
                )
                .param("c", collection_code.clone())
                .param("l", loc_code),
            )
            .await?;
            at_loc_attempted += 1;
        }

        // (:CollectionEvent)-[:COLLECTED_BY]->(:Agent)  (Person OR Group)
        // Resolved by personnel_lookup to the agentCode (= personCode/groupCode).
        if let Some(raw) = cell(&row, "CollectedBy") {
            if let Some(agent_code) = personnel.resolve(&raw) {
                neo.run(
                    cypher(
                        "MATCH (c:CollectionEvent {collectionCode:$c})
                         MATCH (a:Agent {agentCode:$a})
                         MERGE (c)-[:COLLECTED_BY]->(a)",
                    )
                    .param("c", collection_code.clone())
                    .param("a", agent_code),
                )
                .await?;
                by_agent_attempted += 1;
            } else {
                by_agent_dangling_resolve += 1;
            }
        }
    }

    let g_at_loc = neo
        .scalar_i64("MATCH ()-[r:AT_LOCALITY]->() RETURN count(r) AS c", "c")
        .await?;
    let g_by_agent = neo
        .scalar_i64(
            "MATCH (:CollectionEvent)-[r:COLLECTED_BY]->() RETURN count(r) AS c",
            "c",
        )
        .await?;
    tracing::info!(
        n_events = n,
        skipped,
        at_locality_wired = g_at_loc,
        at_locality_dangling = at_loc_attempted - g_at_loc,
        collected_by_wired = g_by_agent,
        collected_by_dangling_match = by_agent_attempted - g_by_agent,
        collected_by_dangling_resolve = by_agent_dangling_resolve,
        "projected _collection"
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
    // DES-002.001: uniqueness moves from `legacyRef` to `collectionCode`.
    for stmt in [
        "CREATE CONSTRAINT collevent_code IF NOT EXISTS FOR (c:CollectionEvent) REQUIRE c.collectionCode IS UNIQUE",
        "CREATE CONSTRAINT collevent_id IF NOT EXISTS FOR (c:CollectionEvent) REQUIRE c.collectionId IS UNIQUE",
    ] {
        neo.run(cypher(stmt)).await?;
    }
    Ok(())
}

async fn validate(src: &Source, neo: &Sink) -> Result<()> {
    let src_n = src.count("_collection").await?;
    let g_total = neo
        .scalar_i64("MATCH (c:CollectionEvent) RETURN count(c) AS c", "c")
        .await?;
    let g_ent = neo
        .scalar_i64(
            "MATCH (c:CollectionEvent:Entomology) RETURN count(c) AS c",
            "c",
        )
        .await?;
    tracing::info!(
        source = src_n,
        graph = g_total,
        ent_labeled = g_ent,
        "collection count"
    );
    if g_total != src_n || g_ent != g_total {
        anyhow::bail!("collections validation FAILED (count or :Entomology label missing)");
    }
    tracing::info!("collections validation: PASS");
    Ok(())
}
