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
use super::users::DATASET_OWNER_USER_ID;
use anyhow::Result;
use ulid::Ulid;

pub async fn project(src: &Source, neo: &Sink) -> Result<()> {
    ensure_constraints(neo).await?;
    neo.run(cypher("MATCH (d:Determination) DETACH DELETE d"))
        .await?;

    let personnel = PersonnelLookup::load(src).await?;

    // --- "current" determination from each _specimen row.
    // DES-002.001: cross-MATCHes now use researcher codes:
    //   Specimen by specimenCode, Taxon by taxonCode, Agent by agentCode.
    // Determination is a non-top entity (no researcher code); the freshly-
    // minted determinationId is its only stable handle within the run.
    let mut n_current = 0i64;
    let mut att_has = 0i64;
    let mut att_of = 0i64;
    let mut att_by = 0i64;
    for row in src
        .rows("SELECT SpecimenCode, SpeciesCode, DeterminedBy, DateDetermined, DateDetFlag FROM `_specimen`")
        .await?
    {
        let Some(sc) = cell(&row, "SpecimenCode") else { continue };
        let sp_code = cell(&row, "SpeciesCode").unwrap_or_default();
        let det_by = cell(&row, "DeterminedBy").unwrap_or_default();
        let det_date = cell(&row, "DateDetermined").unwrap_or_default();
        let det_flag = cell(&row, "DateDetFlag").unwrap_or_default();
        let det_id = create_det(neo, true, &det_date, &det_flag).await?;
        link(neo, "HAS_DETERMINATION", "Specimen", "specimenCode", &sc, "Determination", "determinationId", &det_id).await?;
        att_has += 1;
        if !sp_code.is_empty() {
            link(neo, "OF_TAXON", "Determination", "determinationId", &det_id, "Taxon", "taxonCode", &sp_code).await?;
            att_of += 1;
        }
        if let Some(agent_code) = (!det_by.is_empty()).then(|| personnel.resolve(&det_by)).flatten() {
            link(neo, "DETERMINED_BY", "Determination", "determinationId", &det_id, "Agent", "agentCode", &agent_code).await?;
            att_by += 1;
        }
        n_current += 1;
    }

    // --- historical determinations from _dethistory.
    let mut n_hist = 0i64;
    for row in src.rows("SELECT * FROM `_dethistory`").await? {
        let Some(_id) = cell_i64(&row, "id") else {
            continue;
        };
        let Some(sc) = cell(&row, "SpecimenCode") else {
            continue;
        };
        let sp_code = cell(&row, "SpeciesCode").unwrap_or_default();
        let det_by = cell(&row, "DeterminedBy").unwrap_or_default();
        let det_date = cell(&row, "DateDetermined").unwrap_or_default();
        let det_flag = cell(&row, "DateDetFlag").unwrap_or_default();
        let det_id = create_det(neo, false, &det_date, &det_flag).await?;
        link(
            neo,
            "HAS_DETERMINATION",
            "Specimen",
            "specimenCode",
            &sc,
            "Determination",
            "determinationId",
            &det_id,
        )
        .await?;
        att_has += 1;
        if !sp_code.is_empty() {
            link(
                neo,
                "OF_TAXON",
                "Determination",
                "determinationId",
                &det_id,
                "Taxon",
                "taxonCode",
                &sp_code,
            )
            .await?;
            att_of += 1;
        }
        if let Some(agent_code) = (!det_by.is_empty())
            .then(|| personnel.resolve(&det_by))
            .flatten()
        {
            link(
                neo,
                "DETERMINED_BY",
                "Determination",
                "determinationId",
                &det_id,
                "Agent",
                "agentCode",
                &agent_code,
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

/// Create a single :Determination node. Returns its surrogate id.
/// Plain CREATE rather than MERGE — the subgraph is `DETACH DELETE`'d at the
/// start of the project pass, so no in-run collisions.
async fn create_det(neo: &Sink, current: bool, date: &str, date_flag: &str) -> Result<String> {
    let id = Ulid::new().to_string();
    neo.run(
        cypher(
            "CREATE (d:Determination:Entomology {
                determinationId:$id, createdAt:datetime(), createdBy:$by,
                date:$date, dateFlag:$flag, current:$current,
                updatedAt:datetime(), updatedBy:$by
             })",
        )
        .param("id", id.clone())
        .param("by", DATASET_OWNER_USER_ID)
        .param("date", date)
        .param("flag", date_flag)
        .param("current", current),
    )
    .await?;
    Ok(id)
}

/// MATCH-gated MERGE for one edge. Dangling endpoints silently skip;
/// surfaced via the post-pass `attempted vs graph_count` delta.
/// Caller passes the property name to match on per side (researcher code or
/// surrogate id, depending on the label).
#[allow(clippy::too_many_arguments)]
async fn link(
    neo: &Sink,
    rel: &'static str,
    from_label: &'static str,
    from_prop: &'static str,
    from_value: &str,
    to_label: &'static str,
    to_prop: &'static str,
    to_value: &str,
) -> Result<()> {
    neo.run(
        cypher(&format!(
            "MATCH (a:{from_label} {{{from_prop}:$a}})
             MATCH (b:{to_label} {{{to_prop}:$b}})
             MERGE (a)-[:{rel}]->(b)"
        ))
        .param("a", from_value)
        .param("b", to_value),
    )
    .await
}

async fn ensure_constraints(neo: &Sink) -> Result<()> {
    // Determination is a non-top entity (no researcher code); only the
    // surrogate id has a uniqueness constraint.
    neo.run(cypher(
        "CREATE CONSTRAINT det_id IF NOT EXISTS FOR (d:Determination) REQUIRE d.determinationId IS UNIQUE",
    ))
    .await?;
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
