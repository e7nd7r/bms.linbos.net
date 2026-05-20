//! Determinations concern (DES-002 · entomology ✅ Phase-B scope).
//!
//! Per DES-002, the `:Determination` event node replaces
//! `_specimen.DeterminedBy/DateDetermined` plus the `_dethistory` trail with
//! one uniform determination history per specimen.
//!
//! For each specimen we create:
//! - **One "current" `:Determination:Entomology`** from
//!   `_specimen.DeterminedBy / DateDetermined / SpeciesCode` (legacyRef
//!   `det|<SpecimenCode>|current`, `current: true`).
//! - **One historical `:Determination:Entomology` per `_dethistory` row**
//!   (legacyRef `_dethistory|<id>`, `current: false`).
//!
//! Each `:Determination` carries `HAS_DETERMINATION` from the specimen,
//! `OF_TAXON` to the determined taxon, and `DETERMINED_BY` to the agent.
//! Sequencing is left as a derived value (sort by `date` in queries — keeps
//! the ETL simple; DES-002 leaves `sequence` as a property hint).

use super::personnel_lookup::PersonnelLookup;
use super::sink::{cypher, Sink};
use super::source::{cell, cell_i64, Source};
use anyhow::Result;
use ulid::Ulid;

pub async fn project(src: &Source, neo: &Sink) -> Result<()> {
    ensure_constraints(neo).await?;
    neo.run(cypher("MATCH (d:Determination) DETACH DELETE d"))
        .await?;

    let personnel = PersonnelLookup::load(src).await?;

    // --- "current" determination from each _specimen row.
    let mut n_current = 0i64;
    let mut att_has = 0i64;
    let mut att_of = 0i64;
    let mut att_by = 0i64;
    for row in src
        .rows("SELECT SpecimenCode, SpeciesCode, DeterminedBy, DateDetermined, DateDetFlag FROM `_specimen`")
        .await?
    {
        let Some(sc) = cell(&row, "SpecimenCode") else { continue };
        let det_ref = format!("det|{sc}|current");
        let sp_code = cell(&row, "SpeciesCode").unwrap_or_default();
        let det_by = cell(&row, "DeterminedBy").unwrap_or_default();
        let det_date = cell(&row, "DateDetermined").unwrap_or_default();
        let det_flag = cell(&row, "DateDetFlag").unwrap_or_default();
        upsert_det(neo, &det_ref, true, &det_date, &det_flag).await?;
        link(neo, "HAS_DETERMINATION", "Specimen", &format!("_specimen|{sc}"), "Determination", &det_ref).await?;
        att_has += 1;
        if !sp_code.is_empty() {
            link(neo, "OF_TAXON", "Determination", &det_ref, "Taxon", &format!("_specie|{sp_code}")).await?;
            att_of += 1;
        }
        if let Some(agent_ref) = (!det_by.is_empty()).then(|| personnel.resolve(&det_by)).flatten() {
            link(neo, "DETERMINED_BY", "Determination", &det_ref, "Agent", &agent_ref).await?;
            att_by += 1;
        }
        n_current += 1;
    }

    // --- historical determinations from _dethistory.
    let mut n_hist = 0i64;
    for row in src.rows("SELECT * FROM `_dethistory`").await? {
        let Some(id) = cell_i64(&row, "id") else {
            continue;
        };
        let Some(sc) = cell(&row, "SpecimenCode") else {
            continue;
        };
        let det_ref = format!("_dethistory|{id}");
        let sp_code = cell(&row, "SpeciesCode").unwrap_or_default();
        let det_by = cell(&row, "DeterminedBy").unwrap_or_default();
        let det_date = cell(&row, "DateDetermined").unwrap_or_default();
        let det_flag = cell(&row, "DateDetFlag").unwrap_or_default();
        upsert_det(neo, &det_ref, false, &det_date, &det_flag).await?;
        link(
            neo,
            "HAS_DETERMINATION",
            "Specimen",
            &format!("_specimen|{sc}"),
            "Determination",
            &det_ref,
        )
        .await?;
        att_has += 1;
        if !sp_code.is_empty() {
            link(
                neo,
                "OF_TAXON",
                "Determination",
                &det_ref,
                "Taxon",
                &format!("_specie|{sp_code}"),
            )
            .await?;
            att_of += 1;
        }
        if let Some(agent_ref) = (!det_by.is_empty())
            .then(|| personnel.resolve(&det_by))
            .flatten()
        {
            link(
                neo,
                "DETERMINED_BY",
                "Determination",
                &det_ref,
                "Agent",
                &agent_ref,
            )
            .await?;
            att_by += 1;
        }
        n_hist += 1;
    }

    // Post-pass: actual edge counts + dangling deltas (single round-trip each,
    // instead of two per attempted edge).
    let g_has = neo
        .scalar_i64(
            "MATCH ()-[r:HAS_DETERMINATION]->() RETURN count(r) AS c",
            "c",
        )
        .await?;
    let g_of = neo
        .scalar_i64(
            "MATCH (:Determination)-[r:OF_TAXON]->() RETURN count(r) AS c",
            "c",
        )
        .await?;
    let g_by = neo
        .scalar_i64(
            "MATCH (:Determination)-[r:DETERMINED_BY]->() RETURN count(r) AS c",
            "c",
        )
        .await?;
    tracing::info!(
        n_current,
        n_historical = n_hist,
        has_det_wired = g_has,
        has_det_dangling = att_has - g_has,
        of_taxon_wired = g_of,
        of_taxon_dangling = att_of - g_of,
        determined_by_wired = g_by,
        determined_by_dangling = att_by - g_by,
        "projected :Determination event nodes + edges"
    );

    validate(src, neo, n_current + n_hist).await
}

/// Upsert a single :Determination node with the standard property set.
async fn upsert_det(
    neo: &Sink,
    legacy_ref: &str,
    current: bool,
    date: &str,
    date_flag: &str,
) -> Result<()> {
    let source = if current {
        "_specimen.DeterminedBy"
    } else {
        "_dethistory"
    };
    neo.run(
        cypher(
            "MERGE (d:Determination {legacyRef:$ref})
             ON CREATE SET d.determinationId=$id, d.createdAt=datetime()
             SET d:Entomology,
                 d.legacySource=$src, d.legacyKey=$ref,
                 d.date=$date, d.dateFlag=$flag, d.current=$current,
                 d.updatedAt=datetime(), d.updatedBy='etl:determinations'",
        )
        .param("ref", legacy_ref)
        .param("id", Ulid::new().to_string())
        .param("src", source)
        .param("date", date)
        .param("flag", date_flag)
        .param("current", current),
    )
    .await
}

/// MATCH-gated MERGE for one edge. Dangling endpoints silently skip;
/// surfaced via the post-pass `attempted vs graph_count` delta.
async fn link(
    neo: &Sink,
    rel: &'static str,
    from_label: &'static str,
    from_ref: &str,
    to_label: &'static str,
    to_ref: &str,
) -> Result<()> {
    neo.run(
        cypher(&format!(
            "MATCH (a:{from_label} {{legacyRef:$a}})
             MATCH (b:{to_label} {{legacyRef:$b}})
             MERGE (a)-[:{rel}]->(b)"
        ))
        .param("a", from_ref)
        .param("b", to_ref),
    )
    .await
}

async fn ensure_constraints(neo: &Sink) -> Result<()> {
    for stmt in [
        "CREATE CONSTRAINT det_ent_ref IF NOT EXISTS FOR (d:Determination) REQUIRE d.legacyRef IS UNIQUE",
        "CREATE CONSTRAINT det_id IF NOT EXISTS FOR (d:Determination) REQUIRE d.determinationId IS UNIQUE",
    ] {
        neo.run(cypher(stmt)).await?;
    }
    Ok(())
}

async fn validate(src: &Source, neo: &Sink, expected: i64) -> Result<()> {
    let src_spec = src.count("_specimen").await?;
    let src_hist = src.count("_dethistory").await?;
    let g_total = neo
        .scalar_i64("MATCH (d:Determination) RETURN count(d) AS c", "c")
        .await?;
    let g_ent = neo
        .scalar_i64(
            "MATCH (d:Determination:Entomology) RETURN count(d) AS c",
            "c",
        )
        .await?;
    tracing::info!(
        source_specimens = src_spec,
        source_dethistory = src_hist,
        graph = g_total,
        ent_labeled = g_ent,
        expected,
        "determination count"
    );
    if g_total != expected || g_ent != g_total {
        anyhow::bail!("determinations validation FAILED (count or :Entomology label missing)");
    }
    tracing::info!("determinations validation: PASS");
    Ok(())
}
