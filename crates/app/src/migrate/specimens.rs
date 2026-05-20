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

use super::personnel_lookup::PersonnelLookup;
use super::sink::{cypher, Sink};
use super::source::{cell, cell_i64, Source};
use anyhow::Result;
use mysql_async::Row;
use ulid::Ulid;

pub async fn project(src: &Source, neo: &Sink) -> Result<()> {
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
        let Some(code) = cell(&row, "SpecimenCode") else {
            skipped += 1;
            tracing::warn!("skipping _specimen row with missing SpecimenCode");
            continue;
        };
        let legacy_ref = format!("_specimen|{code}");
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
                "MERGE (s:Specimen {legacyRef:$ref})
                 ON CREATE SET s.specimenId=$sid, s.createdAt=datetime()
                 SET s:Entomology,
                     s.legacySource='_specimen', s.legacyKey=$lk,
                     s.abundance=$abund, s.medium=$medium, s.storage=$storage,
                     s.typeStatus=$type, s.stageSex=$stage,
                     s.datePrepared=$dprep, s.datePrepFlag=$fprep,
                     s.legacyExtra=$extra,
                     s.updatedAt=datetime(), s.updatedBy='etl:specimens'",
            )
            .param("ref", legacy_ref.clone())
            .param("sid", Ulid::new().to_string())
            .param("lk", code.clone())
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

        // FROM_COLLECTION
        if let Some(cc) = cell(&row, "CollectionCode") {
            neo.run(
                cypher(
                    "MATCH (s:Specimen {legacyRef:$s})
                     MATCH (c:CollectionEvent {legacyRef:$c})
                     MERGE (s)-[:FROM_COLLECTION]->(c)",
                )
                .param("s", legacy_ref.clone())
                .param("c", format!("_collection|{cc}")),
            )
            .await?;
            attempted_from += 1;
        }

        // PREPARED_BY (Person|Group from People)
        if let Some(raw) = cell(&row, "PreparedBy") {
            if let Some(agent_ref) = personnel.resolve(&raw) {
                neo.run(
                    cypher(
                        "MATCH (s:Specimen {legacyRef:$s})
                         MATCH (a:Agent {legacyRef:$a})
                         MERGE (s)-[:PREPARED_BY]->(a)",
                    )
                    .param("s", legacy_ref.clone())
                    .param("a", agent_ref),
                )
                .await?;
                attempted_prep += 1;
            }
        }

        // DEPOSITED_AT (Organization) — dedupes via normalized name with People.
        if let Some(inst) = cell(&row, "Deposited") {
            let org_ref = format!("org|{}", inst.trim().to_lowercase());
            // Upsert org in case this is a new one not seen via _personnel.Institution.
            neo.run(
                cypher(
                    "MERGE (o:Organization {legacyRef:$ref})
                     ON CREATE SET o.orgId=$id, o.createdAt=datetime(),
                                   o.legacySource='_specimen.Deposited', o.legacyKey=$ref
                     SET o.name=coalesce(o.name,$name),
                         o.updatedAt=datetime(), o.updatedBy='etl:specimens'",
                )
                .param("ref", org_ref.clone())
                .param("id", Ulid::new().to_string())
                .param("name", inst.trim()),
            )
            .await?;
            neo.run(
                cypher(
                    "MATCH (s:Specimen {legacyRef:$s})
                     MATCH (o:Organization {legacyRef:$o})
                     MERGE (s)-[:DEPOSITED_AT]->(o)",
                )
                .param("s", legacy_ref.clone())
                .param("o", org_ref),
            )
            .await?;
            attempted_dep += 1;
        }
    }
    tracing::info!(n_specimens = n, skipped, "projected _specimen");

    // --- _specimennotes → :Note:Entomology + HAS_NOTE.
    let mut n_notes = 0i64;
    for row in src.rows("SELECT * FROM `_specimennotes`").await? {
        let Some(id) = cell_i64(&row, "id") else {
            continue;
        };
        let Some(sc) = cell(&row, "SpecimenCode") else {
            continue;
        };
        let note_ref = format!("_specimennotes|{id}");
        neo.run(
            cypher(
                "MERGE (n:Note {legacyRef:$ref})
                 ON CREATE SET n.noteId=$nid, n.createdAt=datetime()
                 SET n:Entomology,
                     n.legacySource='_specimennotes', n.legacyKey=$lk,
                     n.text=$text, n.date=$date, n.by=$by,
                     n.updatedAt=datetime(), n.updatedBy='etl:specimens'",
            )
            .param("ref", note_ref.clone())
            .param("nid", Ulid::new().to_string())
            .param("lk", id.to_string())
            .param("text", cell(&row, "NoteText").unwrap_or_default())
            .param("date", cell(&row, "NoteDate").unwrap_or_default())
            .param("by", cell(&row, "NoteBy").unwrap_or_default()),
        )
        .await?;
        neo.run(
            cypher(
                "MATCH (s:Specimen {legacyRef:$s}) MATCH (n:Note {legacyRef:$n})
                 MERGE (s)-[:HAS_NOTE]->(n)",
            )
            .param("s", format!("_specimen|{sc}"))
            .param("n", note_ref),
        )
        .await?;
        n_notes += 1;
    }

    // --- T=1 specimen citations (deferred from References slice).
    let mut spec_cit = 0i64;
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
        neo.run(
            cypher(
                "MATCH (s:Specimen {legacyRef:$s}) MATCH (r:Reference {legacyRef:$r})
                 MERGE (s)-[:CITED_IN]->(r)",
            )
            .param("s", format!("_specimen|{sp}"))
            .param("r", format!("_reference|{rno}")),
        )
        .await?;
        spec_cit += 1;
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
    for stmt in [
        "CREATE CONSTRAINT specimen_ent_ref IF NOT EXISTS FOR (s:Specimen) REQUIRE s.legacyRef IS UNIQUE",
        "CREATE CONSTRAINT specimen_id IF NOT EXISTS FOR (s:Specimen) REQUIRE s.specimenId IS UNIQUE",
        "CREATE CONSTRAINT note_ent_ref IF NOT EXISTS FOR (n:Note) REQUIRE n.legacyRef IS UNIQUE",
    ] {
        neo.run(cypher(stmt)).await?;
    }
    Ok(())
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
