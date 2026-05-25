//! Localities concern (DES-002 · entomology ✅ Phase-B scope).
//!
//! A *locality* is a collecting place — it depends on `:CollectionEvent`
//! (which lives in the Entomology context). Per DES-002 v4, this concern
//! moved from **core** to **entomology** to honour that coupling, and the
//! entity is **domain-namespaced** under cross-cutting principle 7:
//!
//! - **Neo4j label-pair**: `(:Locality:Entomology)` — first applied use of
//!   the generic-label + domain-label pattern (mirrors `(:Taxon:<Rank>)` and
//!   the `Agent` umbrella).
//! - **GraphQL** (later, Phase C): `EntomologyLocality`, optionally
//!   `implements Locality` interface.
//!
//! This slice creates `:Locality:Entomology` nodes from `_locallity`. The
//! `(:CollectionEvent)-[:AT_LOCALITY]->(:Locality:Entomology)` edges land
//! with the **Collections slice** (it owns `:CollectionEvent`). Bridging up
//! to core via `(:Locality:Entomology)-[:WITHIN]->(:Area)` is deferred (not
//! derivable from legacy without inference — `_locallity.StateProvince` is
//! a full name while distribution tokens are abbreviations).
//!
//! Deterministic staging rebuild of the Localities subgraph only.

use super::sink::{cypher, Sink};
use super::source::{cell, cell_i64, Source};
use super::users::DATASET_OWNER_USER_ID;
use anyhow::Result;
use ulid::Ulid;

pub async fn project(src: &Source, neo: &Sink) -> Result<()> {
    ensure_constraints(neo).await?;
    neo.run(cypher("MATCH (l:Locality) DETACH DELETE l"))
        .await?;

    let mut n = 0i64;
    let mut skipped = 0i64;
    for row in src.rows("SELECT * FROM `_locallity`").await? {
        // DES-002.001: `localityCode` (renamed from legacy `locallityCode` /
        // `LocalityCode`) is the researcher-control code and the new MERGE key.
        // No `legacyKey` / `legacyRef` carried forward.
        let Some(code) = cell(&row, "LocalityCode") else {
            skipped += 1;
            tracing::warn!("skipping _locallity row with missing LocalityCode");
            continue;
        };

        // legacyExtra bundles AuxiliaryFields + LocalityNameIndex (principle 4).
        let mut extra = serde_json::Map::new();
        for k in ["AuxiliaryFields", "LocalityNameIndex"] {
            if let Some(v) = cell(&row, k) {
                extra.insert(k.to_string(), serde_json::Value::String(v));
            }
        }
        let extra_json = if extra.is_empty() {
            String::new()
        } else {
            serde_json::Value::Object(extra).to_string()
        };

        let q = cypher(
            "MERGE (l:Locality {localityCode:$code})
             ON CREATE SET l.localityId=$lid, l.createdAt=datetime(),
                           l.createdBy=$by
             SET l:Entomology,
                 l.name=$name, l.country=$country, l.stateProvince=$state,
                 l.district=$district, l.latitude=$lat, l.longitude=$lon,
                 l.latLongAccuracy=$acc, l.elevation=$elev,
                 l.altCoordinate1=$alt1, l.altCoordinate2=$alt2, l.altCoordinate3=$alt3,
                 l.legacyExtra=$extra,
                 l.updatedAt=datetime(), l.updatedBy=$by",
        )
        .param("code", code)
        .param("lid", Ulid::new().to_string())
        .param("by", DATASET_OWNER_USER_ID)
        .param("name", cell(&row, "LocalityName").unwrap_or_default())
        .param("country", cell(&row, "Country").unwrap_or_default())
        .param("state", cell(&row, "StateProvince").unwrap_or_default())
        .param("district", cell(&row, "District").unwrap_or_default())
        .param("lat", cell(&row, "Latitude").unwrap_or_default())
        .param("lon", cell(&row, "Longitude").unwrap_or_default())
        .param("acc", cell(&row, "LatLongAccuracy").unwrap_or_default())
        .param("elev", cell(&row, "Elevation").unwrap_or_default())
        .param("alt1", cell(&row, "AltCoordinate1").unwrap_or_default())
        .param("alt2", cell(&row, "AltCoordinate2").unwrap_or_default())
        .param("alt3", cell(&row, "AltCoordinate3").unwrap_or_default())
        .param("extra", extra_json);
        neo.run(q).await?;
        n += 1;
    }
    tracing::info!(
        n_localities = n,
        skipped,
        "projected _locallity → :Locality:Entomology"
    );

    // Note `_locallity.NumberImages` is a dead denormalized counter (verified
    // during the _images investigation); not projected.
    let _ = cell_i64;

    validate(src, neo).await
}

async fn ensure_constraints(neo: &Sink) -> Result<()> {
    // DES-002.001: uniqueness moves from `legacyRef` to the researcher-control
    // `localityCode`. Surrogate id constraint stays.
    for stmt in [
        "CREATE CONSTRAINT locality_code IF NOT EXISTS FOR (l:Locality) REQUIRE l.localityCode IS UNIQUE",
        "CREATE CONSTRAINT locality_id IF NOT EXISTS FOR (l:Locality) REQUIRE l.localityId IS UNIQUE",
    ] {
        neo.run(cypher(stmt)).await?;
    }
    Ok(())
}

async fn validate(src: &Source, neo: &Sink) -> Result<()> {
    let src_n = src.count("_locallity").await?;
    let g_total = neo
        .scalar_i64("MATCH (l:Locality) RETURN count(l) AS c", "c")
        .await?;
    let g_ent = neo
        .scalar_i64("MATCH (l:Locality:Entomology) RETURN count(l) AS c", "c")
        .await?;
    tracing::info!(
        source = src_n,
        graph = g_total,
        ent_labeled = g_ent,
        "locality count"
    );
    if g_total != src_n || g_ent != g_total {
        tracing::error!("validation: locality count mismatch (Entomology label missing on some)");
        anyhow::bail!("localities validation FAILED");
    }
    tracing::info!("localities validation: PASS");
    Ok(())
}
