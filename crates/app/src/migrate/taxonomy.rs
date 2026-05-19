//! Taxonomy concern (DES-002 · Shape C). Projects the legacy
//! `_kingdom → _phylum → _class → _order → _family → _genus → _specie`
//! main-rank spine into `(:Taxon:<Rank>)` nodes + `(:Taxon)-[:HAS_PARENT]->`.
//!
//! **Scope of this slice (EPIC001-F2-02):** main-rank spine only. Optional
//! ranks (subkingdom/…/subgenus/subspecies/variety), synonyms (`:SYNONYM_OF`),
//! and the `Custom*` → `legacyExtra` blob land in the next iterations — DES-002
//! is the living doc. Idempotent: keyed on `legacyRef = "<table>|<pk>"`.

use super::sink::{cypher, Sink};
use super::source::{cell, cell_i64, Source};
use anyhow::Result;
use ulid::Ulid;

/// One main rank of the legacy spine.
struct Rank {
    table: &'static str,
    rank: &'static str,
    label: &'static str, // Neo4j secondary label (controlled vocabulary)
    ordinal: i64,
    pk: &'static str,
    /// (parent legacy table, FK column in *this* table) — `None` for kingdom.
    parent: Option<(&'static str, &'static str)>,
}

const SPINE: &[Rank] = &[
    Rank {
        table: "_kingdom",
        rank: "kingdom",
        label: "Kingdom",
        ordinal: 20,
        pk: "Kingdom",
        parent: None,
    },
    Rank {
        table: "_phylum",
        rank: "phylum",
        label: "Phylum",
        ordinal: 40,
        pk: "Phylum",
        parent: Some(("_kingdom", "Kingdom")),
    },
    Rank {
        table: "_class",
        rank: "class",
        label: "Class",
        ordinal: 60,
        pk: "_Class",
        parent: Some(("_phylum", "Phylum")),
    },
    Rank {
        table: "_order",
        rank: "order",
        label: "Order",
        ordinal: 90,
        pk: "_Order",
        parent: Some(("_class", "_Class")),
    },
    Rank {
        table: "_family",
        rank: "family",
        label: "Family",
        ordinal: 120,
        pk: "Family",
        parent: Some(("_order", "_Order")),
    },
    Rank {
        table: "_genus",
        rank: "genus",
        label: "Genus",
        ordinal: 150,
        pk: "Genus",
        parent: Some(("_family", "Family")),
    },
    Rank {
        table: "_specie",
        rank: "species",
        label: "Species",
        ordinal: 170,
        pk: "SpeciesCode",
        parent: Some(("_genus", "Genus")),
    },
];

pub async fn project(src: &Source, neo: &Sink) -> Result<()> {
    ensure_constraints(neo).await?;

    for r in SPINE {
        let rows = src.rows(&format!("SELECT * FROM `{}`", r.table)).await?;
        let total = rows.len();
        for row in &rows {
            let Some(pk) = cell(row, r.pk) else { continue };
            let legacy_ref = format!("{}|{}", r.table, pk);
            let taxon_id = Ulid::new().to_string();

            // Per-rank presentation.
            let (canonical, scientific, authorship, status, common, published) =
                if r.rank == "species" {
                    let sp = cell(row, "SpeciesName").unwrap_or_else(|| pk.clone());
                    let genus = cell(row, "Genus").unwrap_or_default();
                    let valid = cell(row, "ValidSpCode");
                    let status = match &valid {
                        Some(v) if *v != pk => "synonym",
                        _ => "accepted",
                    };
                    (
                        sp.clone(),
                        format!("{genus} {sp}").trim().to_string(),
                        cell(row, "SpeciesAuthor").unwrap_or_default(),
                        status.to_string(),
                        cell(row, "CommonName").unwrap_or_default(),
                        cell_i64(row, "Published").unwrap_or(0),
                    )
                } else {
                    (
                        pk.clone(),
                        pk.clone(),
                        String::new(),
                        "accepted".into(),
                        String::new(),
                        -1,
                    )
                };

            // Idempotent upsert. Rank label is from the controlled `SPINE`
            // table (not user input), so string interpolation is safe.
            let q = cypher(&format!(
                "MERGE (t:Taxon {{legacyRef:$ref}})
                 ON CREATE SET t.taxonId=$tid, t.createdAt=datetime()
                 SET t:`{label}`, t.legacySource=$ls, t.legacyKey=$lk,
                     t.rank=$rank, t.rankOrdinal=$ord,
                     t.canonicalName=$canon, t.scientificName=$sci,
                     t.status=$status, t.nameAuthorship=$auth,
                     t.commonName=$common, t.published=$pub,
                     t.updatedAt=datetime(), t.updatedBy='etl:taxonomy'",
                label = r.label
            ))
            .param("ref", legacy_ref.clone())
            .param("tid", taxon_id)
            .param("ls", r.table)
            .param("lk", pk.clone())
            .param("rank", r.rank)
            .param("ord", r.ordinal)
            .param("canon", canonical)
            .param("sci", scientific)
            .param("status", status)
            .param("auth", authorship)
            .param("common", common)
            .param("pub", published);
            neo.run(q).await?;

            // HAS_PARENT (top-down order guarantees the parent exists).
            if let Some((ptable, pfk)) = r.parent {
                if let Some(pval) = cell(row, pfk) {
                    let pref = format!("{ptable}|{pval}");
                    neo.run(
                        cypher(
                            "MATCH (c:Taxon {legacyRef:$cref})
                             MATCH (p:Taxon {legacyRef:$pref})
                             MERGE (c)-[:HAS_PARENT]->(p)",
                        )
                        .param("cref", legacy_ref.clone())
                        .param("pref", pref),
                    )
                    .await?;
                }
            }
        }
        tracing::info!(table = r.table, rank = r.rank, rows = total, "projected");
    }

    validate(src, neo).await
}

async fn ensure_constraints(neo: &Sink) -> Result<()> {
    for stmt in [
        "CREATE CONSTRAINT taxon_legacy_ref IF NOT EXISTS FOR (t:Taxon) REQUIRE t.legacyRef IS UNIQUE",
        "CREATE CONSTRAINT taxon_id IF NOT EXISTS FOR (t:Taxon) REQUIRE t.taxonId IS UNIQUE",
        "CREATE INDEX taxon_canonical IF NOT EXISTS FOR (t:Taxon) ON (t.canonicalName)",
    ] {
        neo.run(cypher(stmt)).await?;
    }
    Ok(())
}

/// Counts + the `parent.rankOrdinal < child.rankOrdinal` invariant (DES-002).
async fn validate(src: &Source, neo: &Sink) -> Result<()> {
    let mut ok = true;
    for r in SPINE {
        let want = src.count(r.table).await?;
        let got = neo
            .scalar_i64(
                &format!("MATCH (t:`{}`) RETURN count(t) AS c", r.label),
                "c",
            )
            .await?;
        let mark = if want == got {
            "ok"
        } else {
            ok = false;
            "MISMATCH"
        };
        tracing::info!(rank = r.rank, source = want, graph = got, "{mark}");
    }

    let bad_edges = neo
        .scalar_i64(
            "MATCH (c:Taxon)-[:HAS_PARENT]->(p:Taxon)
             WHERE p.rankOrdinal >= c.rankOrdinal RETURN count(*) AS c",
            "c",
        )
        .await?;
    if bad_edges > 0 {
        ok = false;
        tracing::error!(bad_edges, "HAS_PARENT ordinal invariant violated");
    }

    if ok {
        tracing::info!("taxonomy validation: PASS");
        Ok(())
    } else {
        anyhow::bail!("taxonomy validation FAILED — see counts/invariants above");
    }
}
