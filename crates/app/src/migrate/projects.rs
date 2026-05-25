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

use super::lookup::LookupRegistry;
use super::sink::{cypher, Sink};
use super::source::{cell, cell_i64, Source};
use super::users::DATASET_OWNER_USER_ID;
use anyhow::Result;
use ulid::Ulid;

pub async fn project(src: &Source, neo: &Sink, registry: &mut LookupRegistry) -> Result<()> {
    ensure_constraints(neo).await?;
    // Reset only the Projects subgraph; IN_PROJECT rels die with the nodes.
    neo.run(cypher("MATCH (p:Project) DETACH DELETE p")).await?;

    // _projects → :Project nodes.
    // F0-02: legacy provenance dropped; project_id → projectId registered
    // for the M2M join (replaces the previous id→legacyRef map).
    let mut n_projects = 0i64;
    for row in src.rows("SELECT id, name, alias FROM `_projects`").await? {
        let Some(id) = cell_i64(&row, "id") else {
            continue;
        };
        let name = cell(&row, "name").unwrap_or_default();
        let alias = cell(&row, "alias").unwrap_or_default();
        let project_id = Ulid::new().to_string();
        registry.projects.insert(id, project_id.clone());
        neo.run(
            cypher(
                "MERGE (p:Project {projectId:$pid})
                 ON CREATE SET p.createdAt=datetime(),
                               p.createdBy=$by
                 SET p.name=$name, p.alias=$alias,
                     p.updatedAt=datetime(), p.updatedBy=$by",
            )
            .param("pid", project_id)
            .param("by", DATASET_OWNER_USER_ID)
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
        let Some(proj_uid) = registry.projects.get(&pid).cloned() else {
            dangling_project_fk += 1;
            continue;
        };
        // DES-002.001 + F0-02: both endpoints matched by their surrogate /
        // researcher codes — no legacy refs anywhere.
        neo.run(
            cypher(
                "MATCH (s:Species {taxonCode:$s}) MATCH (p:Project {projectId:$p})
                 MERGE (s)-[:IN_PROJECT]->(p)",
            )
            .param("s", sp)
            .param("p", proj_uid),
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
    // F0-02: only the surrogate-id constraint remains.
    neo.run(cypher(
        "CREATE CONSTRAINT project_id IF NOT EXISTS FOR (p:Project) REQUIRE p.projectId IS UNIQUE",
    ))
    .await?;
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
