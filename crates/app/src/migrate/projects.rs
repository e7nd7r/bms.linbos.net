//! Projects / Multi-site scoping concern (DES-002 · core ✅ concept).
//!
//! `_projects` → `:Project` nodes (LINBOS, Cerambícidos México).
//! `_project_sp` M2M → `(:Taxon)-[:IN_PROJECT]->(:Project)`. The legacy
//! per-database / per-deployment site split is replaced by a project-scoped
//! API filter over one graph.
//!
//! **Depends on Taxonomy**: requires `:Species` nodes to already be present
//! (`bms migrate taxonomy` or `bms migrate` first). Unresolved species
//! references are warned and skipped — surfaced, not silently dropped.
//!
//! Core, generic, unprefixed (principle 7). Deterministic staging rebuild of
//! the Projects subgraph only; Taxonomy / People untouched.

use super::sink::{cypher, Sink};
use super::source::{cell, cell_i64, Source};
use anyhow::Result;
use std::collections::HashMap;
use ulid::Ulid;

pub async fn project(src: &Source, neo: &Sink) -> Result<()> {
    ensure_constraints(neo).await?;
    // Reset only the Projects subgraph; IN_PROJECT rels die with the nodes.
    neo.run(cypher("MATCH (p:Project) DETACH DELETE p")).await?;

    // _projects → :Project nodes. id → legacyRef map for the M2M join.
    let mut id_to_ref: HashMap<i64, String> = HashMap::new();
    let mut n_projects = 0i64;
    for row in src.rows("SELECT id, name, alias FROM `_projects`").await? {
        let Some(id) = cell_i64(&row, "id") else {
            continue;
        };
        let name = cell(&row, "name").unwrap_or_default();
        let alias = cell(&row, "alias").unwrap_or_default();
        let legacy_ref = format!("_projects|{id}");
        id_to_ref.insert(id, legacy_ref.clone());
        neo.run(
            cypher(
                "MERGE (p:Project {legacyRef:$ref})
                 ON CREATE SET p.projectId=$pid, p.createdAt=datetime()
                 SET p.legacySource='_projects', p.legacyKey=$lk, p.legacyId=$id,
                     p.name=$name, p.alias=$alias,
                     p.updatedAt=datetime(), p.updatedBy='etl:projects'",
            )
            .param("ref", legacy_ref)
            .param("pid", Ulid::new().to_string())
            .param("lk", id.to_string())
            .param("id", id)
            .param("name", name)
            .param("alias", alias),
        )
        .await?;
        n_projects += 1;
    }
    tracing::info!(n_projects, "projected _projects");

    // _project_sp M2M → (:Species)-[:IN_PROJECT]->(:Project). MATCH gates
    // the MERGE: rows whose species/project node is absent are silently
    // skipped — surfaced via the post-pass count delta.
    let mut attempted = 0i64;
    let mut dangling_project_fk = 0i64;
    for row in src
        .rows("SELECT project_id, SpeciesCode FROM `_project_sp`")
        .await?
    {
        let Some(pid) = cell_i64(&row, "project_id") else {
            continue;
        };
        let Some(sp) = cell(&row, "SpeciesCode") else {
            continue;
        };
        let Some(proj_ref) = id_to_ref.get(&pid).cloned() else {
            dangling_project_fk += 1;
            continue;
        };
        // DES-002.001: `:Species` matched by `taxonCode`; `:Project` keeps
        // `legacyRef` (out of F0-01 scope).
        neo.run(
            cypher(
                "MATCH (s:Species {taxonCode:$s}) MATCH (p:Project {legacyRef:$p})
                 MERGE (s)-[:IN_PROJECT]->(p)",
            )
            .param("s", sp)
            .param("p", proj_ref),
        )
        .await?;
        attempted += 1;
    }
    let wired = neo
        .scalar_i64("MATCH ()-[r:IN_PROJECT]->() RETURN count(r) AS c", "c")
        .await?;
    let dangling_species = attempted - wired;
    tracing::info!(
        wired,
        attempted,
        dangling_species,
        dangling_project_fk,
        "projected _project_sp → IN_PROJECT"
    );

    validate(src, neo, wired).await
}

async fn ensure_constraints(neo: &Sink) -> Result<()> {
    for stmt in [
        "CREATE CONSTRAINT project_ref IF NOT EXISTS FOR (p:Project) REQUIRE p.legacyRef IS UNIQUE",
        "CREATE CONSTRAINT project_id IF NOT EXISTS FOR (p:Project) REQUIRE p.projectId IS UNIQUE",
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

    let src_projects = src.count("_projects").await?;
    let src_links = src.count("_project_sp").await?;
    let g_projects = neo
        .scalar_i64("MATCH (p:Project) RETURN count(p) AS c", "c")
        .await?;
    let g_links = neo
        .scalar_i64("MATCH ()-[r:IN_PROJECT]->() RETURN count(r) AS c", "c")
        .await?;

    tracing::info!(source = src_projects, graph = g_projects, "project count");
    tracing::info!(
        source = src_links,
        graph = g_links,
        wired_edges,
        "IN_PROJECT count"
    );

    fail(g_projects == src_projects, "project count mismatch");
    fail(
        g_links == wired_edges,
        "IN_PROJECT count != wired edges (sanity)",
    );
    fail(
        g_links <= src_links,
        "IN_PROJECT exceeds legacy _project_sp count",
    );

    if ok {
        tracing::info!("projects validation: PASS");
        Ok(())
    } else {
        anyhow::bail!("projects validation FAILED — see errors above");
    }
}
