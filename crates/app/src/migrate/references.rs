//! References / Bibliography concern (DES-002 · core ✅ Phase-B scope).
//!
//! Per the legacy investigation, `_reference` is plain descriptive bibliography
//! (no protologue / nomenclatural-act flag) and `_referencelinks` is
//! polymorphic but used only for species (`TableNumber=2`) and specimens
//! (`TableNumber=1`).
//!
//! **This slice handles:**
//! - `_reference` → `:Reference` nodes — verbatim citation fidelity:
//!   `authorVerbatim` / `editorVerbatim` strings only; **no `:Person` parsing**
//!   in Phase B (DM-Q5: `AUTHORED_BY` / `EDITED_BY` / `NAME_PUBLISHED_IN` are
//!   schema-defined but ETL-deferred to a later authorship-enrichment pass).
//! - `_referencelinks` WHERE `TableNumber=2` →
//!   `(:Species)-[:CITED_IN]->(:Reference)`.
//!
//! **Deferred:** `_referencelinks` `TableNumber=1` (specimen citations —
//! just 1 row in legacy) is owned by the **Specimens slice**, which holds
//! the `:Specimen` nodes and wires its own citations.
//!
//! Core, generic, unprefixed (principle 7). Deterministic staging rebuild of
//! the References subgraph only.

use super::lookup::LookupRegistry;
use super::sink::{cypher, Sink};
use super::source::{cell, cell_i64, Source};
use super::users::DATASET_OWNER_USER_ID;
use anyhow::Result;
use ulid::Ulid;

pub async fn project(src: &Source, neo: &Sink, registry: &mut LookupRegistry) -> Result<()> {
    ensure_constraints(neo).await?;
    // Reset only the References subgraph; CITED_IN dies with the nodes.
    neo.run(cypher("MATCH (r:Reference) DETACH DELETE r"))
        .await?;

    // --- _reference → :Reference.
    // DES-002.001 (F0-02): legacy provenance dropped. References are not top
    // entities (no researcher code in v1), so they MERGE on `referenceId` —
    // effectively CREATE per run since the ULID is freshly minted and the
    // subgraph is `DETACH DELETE`'d first. Cross-concern access from
    // specimens.rs goes through `LookupRegistry::references`.
    let mut n_refs = 0i64;
    for row in src.rows("SELECT * FROM `_reference`").await? {
        let Some(rno) = cell_i64(&row, "ReferenceNo") else {
            continue;
        };
        // Bundle the *Index search-helper columns into legacyExtra (verbatim).
        let mut extra = serde_json::Map::new();
        for k in ["AuthorIndex", "TitleIndex", "JournalOrEditedBookIndex"] {
            if let Some(v) = cell(&row, k) {
                extra.insert(k.to_string(), serde_json::Value::String(v));
            }
        }
        let extra_json = if extra.is_empty() {
            String::new()
        } else {
            serde_json::Value::Object(extra).to_string()
        };

        let reference_id = Ulid::new().to_string();
        let q = cypher(
            "MERGE (r:Reference {referenceId:$rid})
             ON CREATE SET r.createdAt=datetime(),
                           r.createdBy=$by
             SET r.referenceType=$rtype, r.title=$title,
                 r.journalOrEditedBook=$jrn, r.volume=$vol, r.pages=$pages,
                 r.year=$year, r.placePublished=$place, r.publisher=$pub,
                 r.url=$url,
                 r.authorVerbatim=$author, r.editorVerbatim=$editor,
                 r.family=$family, r.legacyExtra=$extra,
                 r.updatedAt=datetime(), r.updatedBy=$by",
        )
        .param("rid", reference_id.clone())
        .param("by", DATASET_OWNER_USER_ID)
        .param("rtype", cell(&row, "ReferenceType").unwrap_or_default())
        .param("title", cell(&row, "Title").unwrap_or_default())
        .param("jrn", cell(&row, "JournalOrEditedBook").unwrap_or_default())
        .param("vol", cell(&row, "Volume").unwrap_or_default())
        .param("pages", cell(&row, "Pages").unwrap_or_default())
        .param("year", cell(&row, "_Year").unwrap_or_default())
        .param("place", cell(&row, "PlacePublished").unwrap_or_default())
        .param("pub", cell(&row, "Publisher").unwrap_or_default())
        .param("url", cell(&row, "URL").unwrap_or_default())
        .param("author", cell(&row, "Author").unwrap_or_default())
        .param("editor", cell(&row, "Editor").unwrap_or_default())
        .param("family", cell(&row, "Family").unwrap_or_default())
        .param("extra", extra_json);
        neo.run(q).await?;
        registry.references.insert(rno, reference_id);
        n_refs += 1;
    }
    tracing::info!(n_refs, "projected _reference");

    // --- _referencelinks WHERE TableNumber=2 → (:Species)-[:CITED_IN]->(:Reference).
    // T=1 (specimen citations) deferred to the Specimens slice (1 legacy row).
    let mut attempted = 0i64;
    let mut dangling_legacy_id = 0i64;
    for row in src
        .rows("SELECT ReferenceNo, RecordCode FROM `_referencelinks` WHERE TableNumber=2")
        .await?
    {
        let Some(rno) = cell_i64(&row, "ReferenceNo") else {
            continue;
        };
        let Some(sp) = cell(&row, "RecordCode") else {
            continue;
        };
        // DES-002.001 + F0-02: `:Species` matched by `taxonCode`,
        // `:Reference` by `referenceId` resolved through the registry.
        let Some(ref_id) = registry.references.get(&rno).cloned() else {
            dangling_legacy_id += 1;
            continue;
        };
        neo.run(
            cypher(
                "MATCH (s:Species {taxonCode:$s}) MATCH (r:Reference {referenceId:$r})
                 MERGE (s)-[:CITED_IN]->(r)",
            )
            .param("s", sp)
            .param("r", ref_id),
        )
        .await?;
        attempted += 1;
    }
    if dangling_legacy_id > 0 {
        tracing::warn!(
            dangling_legacy_id,
            "_referencelinks(T=2) rows pointed at unknown ReferenceNo"
        );
    }
    let wired = neo
        .scalar_i64("MATCH ()-[r:CITED_IN]->() RETURN count(r) AS c", "c")
        .await?;
    let dangling = attempted - wired;
    tracing::info!(
        wired,
        attempted,
        dangling,
        "projected _referencelinks(T=2) → CITED_IN"
    );

    validate(src, neo, wired).await
}

async fn ensure_constraints(neo: &Sink) -> Result<()> {
    // F0-02: only the surrogate-id constraint remains (legacyRef gone).
    for stmt in [
        "CREATE CONSTRAINT reference_id IF NOT EXISTS FOR (r:Reference) REQUIRE r.referenceId IS UNIQUE",
        "CREATE INDEX reference_year IF NOT EXISTS FOR (r:Reference) ON (r.year)",
    ] {
        neo.run(cypher(stmt)).await?;
    }
    Ok(())
}

async fn validate(src: &Source, neo: &Sink, wired_edges: i64) -> Result<()> {
    let mut ok = true;
    let mut fail = |cond: bool, msg: &str| {
        if !cond {
            ok = false;
            tracing::error!("validation: {msg}");
        }
    };

    let src_refs = src.count("_reference").await?;
    let src_t2 = src
        .scalar_i64("SELECT COUNT(*) FROM `_referencelinks` WHERE TableNumber=2")
        .await?;
    let src_t1 = src
        .scalar_i64("SELECT COUNT(*) FROM `_referencelinks` WHERE TableNumber=1")
        .await?;
    let g_refs = neo
        .scalar_i64("MATCH (r:Reference) RETURN count(r) AS c", "c")
        .await?;
    let g_cited = neo
        .scalar_i64("MATCH ()-[r:CITED_IN]->() RETURN count(r) AS c", "c")
        .await?;

    tracing::info!(source = src_refs, graph = g_refs, "reference count");
    tracing::info!(
        source_t2 = src_t2,
        graph = g_cited,
        wired_edges,
        "CITED_IN (T=2 species) count"
    );
    tracing::info!(
        deferred_to_specimens = src_t1,
        "T=1 specimen citations (DES-002 — Specimens slice owns them)"
    );

    fail(g_refs == src_refs, "reference count mismatch");
    fail(
        g_cited == wired_edges,
        "CITED_IN count != wired edges (sanity)",
    );
    fail(g_cited <= src_t2, "CITED_IN exceeds legacy T=2 link count");

    if ok {
        tracing::info!("references validation: PASS");
        Ok(())
    } else {
        anyhow::bail!("references validation FAILED — see errors above");
    }
}
