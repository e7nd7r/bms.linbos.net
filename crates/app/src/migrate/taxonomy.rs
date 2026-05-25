//! Taxonomy concern (DES-002 · Shape C).
//!
//! Projects the legacy `_kingdom…_specie` spine into `(:Taxon:<Rank>)` nodes
//! wired by `(:Taxon)-[:HAS_PARENT]->`, with:
//!
//! - **Optional ranks as nodes-when-present** (superkingdom…subgenus): the
//!   denormalized optional-rank columns on each child main-rank row become
//!   their own deduplicated nodes, inserted into the `HAS_PARENT` chain
//!   between the main ranks.
//! - **Synonyms** (`:SYNONYM_OF {oldName}`): direction/existence from
//!   `_specie.ValidSpCode`, `oldName` carried verbatim from `_synonymes`.
//!   Synonyms are kept **off** the `HAS_PARENT` spine (they attach to the
//!   accepted name only). Chains (`A→B→C`) are collapsed to the terminal
//!   accepted taxon and reported (DES-002 no-chains invariant).
//! - `Custom*` / freeform columns → one `legacyExtra` JSON blob (principle 4).
//!
//! Staging is rebuilt deterministically each run (`DETACH DELETE :Taxon`) —
//! disposable Stage-1 semantics; the outcome is idempotent.
//!
//! **Deferred (DES-002 living):** `_specie.Subspecies` / `.Variety` are the
//! on-row trinomial suffix (not separate grouping rows); kept verbatim as
//! `infraSubspecies` / `infraVariety` properties this slice — promoting them
//! to subspecies/variety nodes needs a synthetic-node modeling call.

use super::sink::{cypher, Sink};
use super::source::{cell, cell_i64, Source};
use super::users::DATASET_OWNER_USER_ID;
use anyhow::Result;
use mysql_async::Row;
use std::collections::HashMap;
use ulid::Ulid;

struct OptCol {
    col: &'static str,
    rank: &'static str,
    label: &'static str,
    ordinal: i64,
}

struct Rank {
    table: &'static str,
    rank: &'static str,
    label: &'static str,
    ordinal: i64,
    pk: &'static str,
    /// (parent legacy table, FK column in *this* table) — `None` for kingdom.
    parent: Option<(&'static str, &'static str)>,
    /// Optional ranks denormalized on this table, ascending ordinal, that sit
    /// between the FK parent and this rank in the `HAS_PARENT` chain.
    opts: &'static [OptCol],
}

const SPINE: &[Rank] = &[
    Rank {
        table: "_kingdom",
        rank: "kingdom",
        label: "Kingdom",
        ordinal: 20,
        pk: "Kingdom",
        parent: None,
        opts: &[OptCol {
            col: "Superkingdom",
            rank: "superkingdom",
            label: "Superkingdom",
            ordinal: 10,
        }],
    },
    Rank {
        table: "_phylum",
        rank: "phylum",
        label: "Phylum",
        ordinal: 40,
        pk: "Phylum",
        parent: Some(("_kingdom", "Kingdom")),
        opts: &[OptCol {
            col: "Subkingdom",
            rank: "subkingdom",
            label: "Subkingdom",
            ordinal: 30,
        }],
    },
    Rank {
        table: "_class",
        rank: "class",
        label: "Class",
        ordinal: 60,
        pk: "_Class",
        parent: Some(("_phylum", "Phylum")),
        opts: &[OptCol {
            col: "Subphylum",
            rank: "subphylum",
            label: "Subphylum",
            ordinal: 50,
        }],
    },
    Rank {
        table: "_order",
        rank: "order",
        label: "Order",
        ordinal: 90,
        pk: "_Order",
        parent: Some(("_class", "_Class")),
        opts: &[
            OptCol {
                col: "SubClass",
                rank: "subclass",
                label: "Subclass",
                ordinal: 70,
            },
            OptCol {
                col: "Superorder",
                rank: "superorder",
                label: "Superorder",
                ordinal: 80,
            },
        ],
    },
    Rank {
        table: "_family",
        rank: "family",
        label: "Family",
        ordinal: 120,
        pk: "Family",
        parent: Some(("_order", "_Order")),
        opts: &[
            OptCol {
                col: "Suborder",
                rank: "suborder",
                label: "Suborder",
                ordinal: 100,
            },
            OptCol {
                col: "Superfamily",
                rank: "superfamily",
                label: "Superfamily",
                ordinal: 110,
            },
        ],
    },
    Rank {
        table: "_genus",
        rank: "genus",
        label: "Genus",
        ordinal: 150,
        pk: "Genus",
        parent: Some(("_family", "Family")),
        opts: &[
            OptCol {
                col: "Subfamily",
                rank: "subfamily",
                label: "Subfamily",
                ordinal: 130,
            },
            OptCol {
                col: "Tribe",
                rank: "tribe",
                label: "Tribe",
                ordinal: 140,
            },
        ],
    },
    Rank {
        table: "_specie",
        rank: "species",
        label: "Species",
        ordinal: 170,
        pk: "SpeciesCode",
        parent: Some(("_genus", "Genus")),
        opts: &[OptCol {
            col: "Subgenus",
            rank: "subgenus",
            label: "Subgenus",
            ordinal: 160,
        }],
    },
];

pub async fn project(src: &Source, neo: &Sink) -> Result<()> {
    ensure_constraints(neo).await?;
    // Deterministic rebuild of the disposable staging subgraph.
    neo.run(cypher("MATCH (t:Taxon) DETACH DELETE t")).await?;

    // (SpeciesCode -> ValidSpCode) for every species, for synonym resolution.
    let mut valid_of: HashMap<String, String> = HashMap::new();
    // unordered {a,b} -> oldName, from the bidirectional `_synonymes` table.
    let mut old_name: HashMap<(String, String), bool> = HashMap::new();
    for row in src
        .rows("SELECT SpeciesCode, Synonyme, OldName FROM `_synonymes`")
        .await?
    {
        let (Some(a), Some(b)) = (cell(&row, "SpeciesCode"), cell(&row, "Synonyme")) else {
            continue;
        };
        let flag = cell_i64(&row, "OldName").unwrap_or(0) != 0;
        old_name.insert(pair(&a, &b), flag);
    }

    for r in SPINE {
        let rows = src.rows(&format!("SELECT * FROM `{}`", r.table)).await?;
        let total = rows.len();
        for row in &rows {
            // DES-002.001: the researcher-control `taxonCode` (renamed from
            // legacy `recordCode`) is the new MERGE key.
            // For species/subspecies rows: taxonCode = pk (i.e. _specie.RecordCode).
            // For derived ranks (genus, subfamily, family, ...): taxonCode is
            // the column value at that rank (handled in the inner loop below).
            let Some(pk) = cell(row, r.pk) else { continue };
            let taxon_code = pk.clone();

            let is_species = r.rank == "species";
            let valid = if is_species {
                cell(row, "ValidSpCode")
            } else {
                None
            };
            let status = match &valid {
                Some(v) if *v != pk => "synonym",
                _ => "accepted",
            };
            if is_species {
                valid_of.insert(pk.clone(), valid.clone().unwrap_or_else(|| pk.clone()));
            }

            let (canonical, scientific, authorship, common, published) = if is_species {
                let sp = cell(row, "SpeciesName").unwrap_or_else(|| pk.clone());
                let genus = cell(row, "Genus").unwrap_or_default();
                (
                    sp.clone(),
                    format!("{genus} {sp}").trim().to_string(),
                    cell(row, "SpeciesAuthor").unwrap_or_default(),
                    cell(row, "CommonName").unwrap_or_default(),
                    cell_i64(row, "Published").unwrap_or(0),
                )
            } else {
                (pk.clone(), pk.clone(), String::new(), String::new(), -1)
            };

            upsert(
                neo,
                &taxon_code,
                r.label,
                r.rank,
                r.ordinal,
                &canonical,
                &scientific,
                &authorship,
                status,
                &common,
                published,
                &legacy_extra(row),
            )
            .await?;

            // Synonyms attach via SYNONYM_OF only — never the HAS_PARENT spine.
            if status == "synonym" {
                continue;
            }

            // Build the local chain: FK-parent → present optionals → this node.
            // `prev` carries the parent's taxonCode.
            //
            // For species/subspecies the code is the legacy RecordCode (clean).
            // For derived ranks (genus, subfamily, family, ...) we encode the
            // full path — `<rank>|<parent-code>|<value>` — so two derived
            // taxa with the same name at different ranks (the legacy data has
            // tribe "Acanthocinini" vs subfamily "Acanthocinini", etc.) stay
            // distinct, and a subgenus declared under two different genera
            // produces two distinct subgenus nodes (matches pre-F0-01 Phase-B
            // behaviour). Curators don't see these codes; they're plumbing.
            let mut prev: Option<String> = r.parent.and_then(|(_pt, pfk)| cell(row, pfk));
            for o in r.opts {
                let Some(v) = cell(row, o.col) else { continue };
                let derived_code =
                    format!("{}|{}|{}", o.rank, prev.as_deref().unwrap_or("ROOT"), v);
                upsert(
                    neo,
                    &derived_code,
                    o.label,
                    o.rank,
                    o.ordinal,
                    &v,
                    &v,
                    "",
                    "accepted",
                    "",
                    -1,
                    "",
                )
                .await?;
                if let Some(p) = &prev {
                    has_parent(neo, &derived_code, p).await?;
                }
                prev = Some(derived_code);
            }
            if let Some(p) = &prev {
                has_parent(neo, &taxon_code, p).await?;
            }
        }
        tracing::info!(table = r.table, rank = r.rank, rows = total, "projected");
    }

    project_synonyms(neo, &valid_of, &old_name).await?;
    validate(src, neo, &valid_of).await
}

/// Resolve each synonym to its **terminal accepted** species (collapsing
/// `A→B→C` ⇒ `A→C`), then create `(:syn)-[:SYNONYM_OF {oldName}]->(:acc)`.
async fn project_synonyms(
    neo: &Sink,
    valid_of: &HashMap<String, String>,
    old_name: &HashMap<(String, String), bool>,
) -> Result<()> {
    let mut edges = 0usize;
    let mut collapsed = 0usize;
    let mut dangling = 0usize;
    for (code, direct_valid) in valid_of {
        if direct_valid == code {
            continue; // accepted
        }
        // Follow ValidSpCode to the terminal accepted code (cycle-guarded).
        let mut cur = direct_valid.clone();
        let mut hops = 0;
        while let Some(next) = valid_of.get(&cur) {
            if next == &cur || hops > 64 {
                break;
            }
            cur = next.clone();
            hops += 1;
        }
        if hops > 1 {
            collapsed += 1;
        }
        if !valid_of.contains_key(&cur) {
            dangling += 1;
            tracing::warn!(synonym = code, target = cur, "SYNONYM_OF target missing");
            continue;
        }
        let flag = *old_name
            .get(&pair(code, &cur))
            .or_else(|| old_name.get(&pair(code, direct_valid)))
            .unwrap_or(&false);
        neo.run(
            cypher(
                "MATCH (s:Taxon {taxonCode:$s}) MATCH (a:Taxon {taxonCode:$a})
                 MERGE (s)-[r:SYNONYM_OF]->(a) SET r.oldName=$old",
            )
            .param("s", code.clone())
            .param("a", cur.clone())
            .param("old", flag),
        )
        .await?;
        edges += 1;
    }
    tracing::info!(
        edges,
        collapsed_chains = collapsed,
        dangling,
        "synonyms projected"
    );
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn upsert(
    neo: &Sink,
    taxon_code: &str,
    label: &str,
    rank: &str,
    ordinal: i64,
    canonical: &str,
    scientific: &str,
    authorship: &str,
    status: &str,
    common: &str,
    published: i64,
    legacy_extra: &str,
) -> Result<()> {
    // Label is from the controlled `SPINE` table, never user input.
    let q = cypher(&format!(
        "MERGE (t:Taxon {{taxonCode:$code}})
         ON CREATE SET t.taxonId=$tid, t.createdAt=datetime(),
                       t.createdBy=$by
         SET t:`{label}`,
             t.rank=$rank, t.rankOrdinal=$ord,
             t.canonicalName=$canon, t.scientificName=$sci,
             t.status=$status, t.nameAuthorship=$auth,
             t.commonName=$common, t.published=$pub, t.legacyExtra=$extra,
             t.updatedAt=datetime(), t.updatedBy=$by"
    ))
    .param("code", taxon_code)
    .param("tid", Ulid::new().to_string())
    .param("by", DATASET_OWNER_USER_ID)
    .param("rank", rank)
    .param("ord", ordinal)
    .param("canon", canonical)
    .param("sci", scientific)
    .param("status", status)
    .param("auth", authorship)
    .param("common", common)
    .param("pub", published)
    .param("extra", legacy_extra);
    neo.run(q).await
}

async fn has_parent(neo: &Sink, child_code: &str, parent_code: &str) -> Result<()> {
    neo.run(
        cypher(
            "MATCH (c:Taxon {taxonCode:$c}) MATCH (p:Taxon {taxonCode:$p})
             MERGE (c)-[:HAS_PARENT]->(p)",
        )
        .param("c", child_code)
        .param("p", parent_code),
    )
    .await
}

/// Unordered key for the symmetric `_synonymes` pair.
fn pair(a: &str, b: &str) -> (String, String) {
    if a <= b {
        (a.to_string(), b.to_string())
    } else {
        (b.to_string(), a.to_string())
    }
}

/// `Custom*` / freeform columns → one JSON `legacyExtra` blob (principle 4).
fn legacy_extra(row: &Row) -> String {
    let mut map = serde_json::Map::new();
    for col in row.columns_ref() {
        let name = col.name_str();
        let keep =
            name.contains("Custom") || matches!(name.as_ref(), "AuxiliaryFields" | "jsonData");
        if keep {
            if let Some(v) = cell(row, name.as_ref()) {
                map.insert(name.into_owned(), serde_json::Value::String(v));
            }
        }
    }
    if map.is_empty() {
        String::new()
    } else {
        serde_json::Value::Object(map).to_string()
    }
}

async fn ensure_constraints(neo: &Sink) -> Result<()> {
    // DES-002.001: uniqueness moves from `legacyRef` to `taxonCode`.
    for stmt in [
        "CREATE CONSTRAINT taxon_code IF NOT EXISTS FOR (t:Taxon) REQUIRE t.taxonCode IS UNIQUE",
        "CREATE CONSTRAINT taxon_id IF NOT EXISTS FOR (t:Taxon) REQUIRE t.taxonId IS UNIQUE",
        "CREATE INDEX taxon_canonical IF NOT EXISTS FOR (t:Taxon) ON (t.canonicalName)",
    ] {
        neo.run(cypher(stmt)).await?;
    }
    Ok(())
}

/// Counts + DES-002 invariants.
async fn validate(src: &Source, neo: &Sink, valid_of: &HashMap<String, String>) -> Result<()> {
    let mut ok = true;
    let mut fail = |cond: bool, msg: &str| {
        if !cond {
            ok = false;
            tracing::error!("validation: {msg}");
        }
    };

    // Main-rank node counts must equal the source tables.
    for r in SPINE {
        let want = src.count(r.table).await?;
        let got = neo
            .scalar_i64(
                &format!("MATCH (t:`{}`) RETURN count(t) AS c", r.label),
                "c",
            )
            .await?;
        if want != got {
            fail(false, &format!("{} count {got} != source {want}", r.rank));
        }
        tracing::info!(rank = r.rank, source = want, graph = got, "count");
    }
    // Optional-rank node tallies (informational).
    for r in SPINE {
        for o in r.opts {
            let n = neo
                .scalar_i64(
                    &format!("MATCH (t:`{}`) RETURN count(t) AS c", o.label),
                    "c",
                )
                .await?;
            tracing::info!(rank = o.rank, graph = n, "optional rank");
        }
    }

    // HAS_PARENT ordinal invariant (now spans optional ranks too).
    let bad_ord = neo
        .scalar_i64(
            "MATCH (c:Taxon)-[:HAS_PARENT]->(p:Taxon)
             WHERE p.rankOrdinal >= c.rankOrdinal RETURN count(*) AS c",
            "c",
        )
        .await?;
    fail(
        bad_ord == 0,
        &format!("{bad_ord} HAS_PARENT ordinal violations"),
    );

    // At most one parent per taxon.
    let multi = neo
        .scalar_i64(
            "MATCH (c:Taxon)-[:HAS_PARENT]->() WITH c, count(*) AS n
             WHERE n > 1 RETURN count(c) AS c",
            "c",
        )
        .await?;
    fail(multi == 0, &format!("{multi} taxa with >1 parent"));

    // Synonyms: count matches legacy, are off the spine, target accepted only.
    let want_syn = valid_of.iter().filter(|(k, v)| k != v).count() as i64;
    let got_syn = neo
        .scalar_i64("MATCH ()-[r:SYNONYM_OF]->() RETURN count(r) AS c", "c")
        .await?;
    // (dangling targets are skipped+warned, so graph edges may be <= legacy)
    fail(
        got_syn <= want_syn && got_syn > 0,
        &format!("SYNONYM_OF {got_syn} vs legacy {want_syn}"),
    );

    let syn_with_parent = neo
        .scalar_i64(
            "MATCH (s:Taxon {status:'synonym'})-[:HAS_PARENT]->() RETURN count(s) AS c",
            "c",
        )
        .await?;
    fail(
        syn_with_parent == 0,
        &format!("{syn_with_parent} synonyms on HAS_PARENT spine"),
    );

    let chained = neo
        .scalar_i64(
            "MATCH (:Taxon)-[:SYNONYM_OF]->(a:Taxon)-[:SYNONYM_OF]->() RETURN count(a) AS c",
            "c",
        )
        .await?;
    fail(
        chained == 0,
        &format!("{chained} SYNONYM_OF chains (target not accepted)"),
    );

    tracing::info!(synonyms = got_syn, "synonym edges");

    if ok {
        tracing::info!("taxonomy validation: PASS");
        Ok(())
    } else {
        anyhow::bail!("taxonomy validation FAILED — see errors above");
    }
}
