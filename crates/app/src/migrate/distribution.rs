//! Distribution concern (DES-002 · core ✅ Phase-B scope).
//!
//! Generic biodiversity-distribution primitive (decoupled from the legacy
//! Mexican-state CSV):
//!
//! - `:Area {areaId, scheme, code, name, legacyKey}` — `scheme` is a
//!   controlled vocabulary of area schemes (`linbos-mx-state` for the verbatim
//!   legacy abbreviations; `iso-3166-1`/`iso-3166-2`/biogeographic later).
//! - `(:Area)-[:WITHIN]->(:Area)` hierarchy (defined; populated by enrichment).
//! - `(:Species)-[:OCCURS_IN]->(:Area)` — bare presence in Phase B.
//!
//! Phase-B mapping (DM-Q7 resolved): split `_specie.Distribution` CSV →
//! `:Area {scheme:"linbos-mx-state"}` **verbatim**. ISO crosswalks via
//! `(:Area)-[:SAME_AS]->(:Area)` are an additive deferred enrichment — never
//! a lossy in-place rewrite.
//!
//! Core, generic, unprefixed (principle 7). Requires Taxonomy. Deterministic
//! staging rebuild of the Distribution subgraph only.

use super::sink::{cypher, Sink};
use super::source::{cell, Source};
use anyhow::Result;
use std::collections::HashSet;
use ulid::Ulid;

const SCHEME: &str = "linbos-mx-state";
const ISO_COUNTRY: &str = "iso-3166-1";
const ISO_SUBDIV: &str = "iso-3166-2";

/// Bundled Natural Earth 1:10m geometry, filtered to Mexico. Public-domain
/// (CC0) — see `crates/app/data/CREDITS.md`. Embedded at compile time so the
/// ETL has zero runtime data dependencies.
const NE_ADMIN0: &str = include_str!("../../data/mx-admin0.geojson");
const NE_ADMIN1: &str = include_str!("../../data/mx-admin1.geojson");
const GEOMETRY_SOURCE: &str = "natural-earth-10m";

/// Curated reference mapping `linbos-mx-state` → ISO 3166-2:MX subdivision
/// codes + canonical Spanish names. Applied as an **additive** crosswalk
/// (`SAME_AS`) — the verbatim legacy `:Area` nodes are preserved (DM-Q7).
/// The "M" token in legacy is junk data and has no ISO equivalent — left
/// without a crosswalk so it's visible as such.
const ISO_MX_STATES: &[(&str, &str, &str)] = &[
    ("Ags.", "MX-AGU", "Aguascalientes"),
    ("B.C.", "MX-BCN", "Baja California"),
    ("B.C.S.", "MX-BCS", "Baja California Sur"),
    ("Camp.", "MX-CAM", "Campeche"),
    ("Chis.", "MX-CHP", "Chiapas"),
    ("Chih.", "MX-CHH", "Chihuahua"),
    ("Coah.", "MX-COA", "Coahuila"),
    ("Col.", "MX-COL", "Colima"),
    ("D.F.", "MX-CMX", "Ciudad de México"),
    ("Dgo.", "MX-DUR", "Durango"),
    ("Gto.", "MX-GUA", "Guanajuato"),
    ("Gro.", "MX-GRO", "Guerrero"),
    ("Hgo.", "MX-HID", "Hidalgo"),
    ("Jal.", "MX-JAL", "Jalisco"),
    ("Méx.", "MX-MEX", "México"),
    ("Mich.", "MX-MIC", "Michoacán"),
    ("Mor.", "MX-MOR", "Morelos"),
    ("Nay.", "MX-NAY", "Nayarit"),
    ("N.L.", "MX-NLE", "Nuevo León"),
    ("Oax.", "MX-OAX", "Oaxaca"),
    ("Pue.", "MX-PUE", "Puebla"),
    ("Qro.", "MX-QUE", "Querétaro"),
    ("Q. Roo.", "MX-ROO", "Quintana Roo"),
    ("S.L.P.", "MX-SLP", "San Luis Potosí"),
    ("Sin.", "MX-SIN", "Sinaloa"),
    ("Son.", "MX-SON", "Sonora"),
    ("Tab.", "MX-TAB", "Tabasco"),
    ("Tamps.", "MX-TAM", "Tamaulipas"),
    ("Tlax.", "MX-TLA", "Tlaxcala"),
    ("Ver.", "MX-VER", "Veracruz"),
    ("Yuc.", "MX-YUC", "Yucatán"),
    ("Zac.", "MX-ZAC", "Zacatecas"),
];

pub async fn project(src: &Source, neo: &Sink) -> Result<()> {
    ensure_constraints(neo).await?;
    // Reset only the Distribution subgraph (Areas + OCCURS_IN/SAME_AS/WITHIN).
    neo.run(cypher("MATCH (a:Area) DETACH DELETE a")).await?;

    // Pass 1: collect distinct distribution tokens across all species, then
    // upsert each as one :Area node (deduped).
    let rows = src
        .rows("SELECT SpeciesCode, Distribution FROM `_specie` WHERE Distribution IS NOT NULL AND Distribution <> ''")
        .await?;
    let mut tokens: HashSet<String> = HashSet::new();
    let mut pairs: Vec<(String, String)> = Vec::new();
    for row in &rows {
        let Some(sp) = cell(row, "SpeciesCode") else {
            continue;
        };
        let Some(dist) = cell(row, "Distribution") else {
            continue;
        };
        for t in dist.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()) {
            let tok = t.to_string();
            tokens.insert(tok.clone());
            pairs.push((sp.clone(), tok));
        }
    }
    let n_tokens = tokens.len() as i64;
    for tok in &tokens {
        // F0-02: `:Area` natural composite key is `(scheme, code)` — MERGE
        // on that, drop legacy provenance fields.
        neo.run(
            cypher(
                "MERGE (a:Area {scheme:$scheme, code:$code})
                 ON CREATE SET a.areaId=$id, a.createdAt=datetime(),
                               a.createdBy=$by
                 SET a.name=$name,
                     a.updatedAt=datetime(), a.updatedBy=$by",
            )
            .param("id", Ulid::new().to_string())
            .param("by", super::users::DATASET_OWNER_USER_ID)
            .param("scheme", SCHEME)
            .param("code", tok.clone())
            .param("name", tok.clone()),
        )
        .await?;
    }
    tracing::info!(n_tokens, scheme = SCHEME, "projected :Area");

    // Pass 2: OCCURS_IN edges.
    // F0-02: both endpoints matched by stable, non-legacy keys.
    let mut attempted = 0i64;
    for (sp, tok) in &pairs {
        neo.run(
            cypher(
                "MATCH (s:Species {taxonCode:$s})
                 MATCH (a:Area {scheme:$scheme, code:$code})
                 MERGE (s)-[:OCCURS_IN]->(a)",
            )
            .param("s", sp.clone())
            .param("scheme", SCHEME)
            .param("code", tok.clone()),
        )
        .await?;
        attempted += 1;
    }
    let wired = neo
        .scalar_i64("MATCH ()-[r:OCCURS_IN]->() RETURN count(r) AS c", "c")
        .await?;
    let dangling = attempted - wired;
    tracing::info!(wired, attempted, dangling, "projected OCCURS_IN");

    // Pass 3: ISO 3166 crosswalk + country hierarchy (additive, principle 7).
    upsert_iso_area(neo, ISO_COUNTRY, "MX", "Mexico").await?;
    let mut iso_states = 0i64;
    for (token, iso_code, iso_name) in ISO_MX_STATES {
        upsert_iso_area(neo, ISO_SUBDIV, iso_code, iso_name).await?;
        iso_states += 1;
        // state WITHIN country
        neo.run(
            cypher(
                "MATCH (sub:Area {scheme:$ss, code:$sc})
                 MATCH (c:Area {scheme:$cs, code:$cc})
                 MERGE (sub)-[:WITHIN]->(c)",
            )
            .param("ss", ISO_SUBDIV)
            .param("sc", *iso_code)
            .param("cs", ISO_COUNTRY)
            .param("cc", "MX"),
        )
        .await?;
        // verbatim SAME_AS iso state (MATCH-gated: skips tokens not in this run)
        neo.run(
            cypher(
                "MATCH (v:Area {scheme:$vs, code:$vc})
                 MATCH (i:Area {scheme:$is, code:$ic})
                 MERGE (v)-[:SAME_AS]->(i)",
            )
            .param("vs", SCHEME)
            .param("vc", *token)
            .param("is", ISO_SUBDIV)
            .param("ic", *iso_code),
        )
        .await?;
    }
    let g_same_as = neo
        .scalar_i64("MATCH ()-[r:SAME_AS]->() RETURN count(r) AS c", "c")
        .await?;
    let g_within = neo
        .scalar_i64("MATCH ()-[r:WITHIN]->() RETURN count(r) AS c", "c")
        .await?;
    tracing::info!(
        iso_states,
        iso_country = 1,
        same_as = g_same_as,
        within = g_within,
        unmapped_verbatim = n_tokens - g_same_as,
        "projected ISO 3166 crosswalk + hierarchy"
    );

    // Pass 4: attach Natural Earth geometry (GeoJSON + centroid + bbox) to the
    // ISO `:Area` nodes. Verbatim and other-scheme areas reach geometry via
    // [:SAME_AS] traversal — no copy, no fabrication.
    attach_geometry(neo).await?;

    validate(src, neo, n_tokens, wired).await
}

// --- Natural Earth geometry loader -----------------------------------------

/// Normalise NE's ISO code quirks: the legacy `MX-DIF` becomes the modern
/// `MX-CMX` (post-2016 ISO 3166-2:MX rename); the stray `MX-X01~` is junk.
fn iso_code_norm(s: &str) -> Option<String> {
    let t = s.trim();
    if t.is_empty() || t.ends_with('~') {
        return None;
    }
    Some(match t {
        "MX-DIF" => "MX-CMX".to_string(),
        other => other.to_string(),
    })
}

/// Recursively walk a GeoJSON coordinate tree and collect `(lat, lon)` pairs.
/// GeoJSON convention: `[lon, lat]` per position.
fn walk_coords(v: &serde_json::Value, out: &mut Vec<(f64, f64)>) {
    if let Some(arr) = v.as_array() {
        if arr.len() >= 2 && arr.iter().take(2).all(|x| x.is_number()) {
            let lon = arr[0].as_f64().unwrap_or(0.0);
            let lat = arr[1].as_f64().unwrap_or(0.0);
            out.push((lat, lon));
        } else {
            for x in arr {
                walk_coords(x, out);
            }
        }
    }
}

fn bbox(geom: &serde_json::Value) -> Option<(f64, f64, f64, f64)> {
    let coords = geom.get("coordinates")?;
    let mut pts = Vec::new();
    walk_coords(coords, &mut pts);
    if pts.is_empty() {
        return None;
    }
    let (mut min_lat, mut max_lat) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut min_lon, mut max_lon) = (f64::INFINITY, f64::NEG_INFINITY);
    for (lat, lon) in &pts {
        if *lat < min_lat {
            min_lat = *lat;
        }
        if *lat > max_lat {
            max_lat = *lat;
        }
        if *lon < min_lon {
            min_lon = *lon;
        }
        if *lon > max_lon {
            max_lon = *lon;
        }
    }
    Some((min_lat, max_lat, min_lon, max_lon))
}

/// Stores the geometry as an **RFC 7946 GeoJSON `Feature`** — drop-in
/// renderable in Leaflet / D3 / Mapbox GL / MapLibre GL / OpenLayers /
/// deck.gl / Google Maps / QGIS. Includes top-level `bbox` (RFC 7946 §5)
/// and `id` for engine-side caching; `properties` carries scheme/code/name
/// so map labels/popups work with no extra lookup.
#[allow(clippy::too_many_arguments)]
async fn set_geometry(
    neo: &Sink,
    scheme: &str,
    code: &str,
    name: &str,
    geometry: &serde_json::Value,
    cen_lat: f64,
    cen_lon: f64,
) -> Result<()> {
    let (min_lat, max_lat, min_lon, max_lon) = bbox(geometry).unwrap_or((0.0, 0.0, 0.0, 0.0));
    let feature = serde_json::json!({
        "type": "Feature",
        "id": format!("{scheme}|{code}"),
        // RFC 7946 §5: bbox is [west, south, east, north].
        "bbox": [min_lon, min_lat, max_lon, max_lat],
        "properties": {
            "scheme": scheme,
            "code": code,
            "name": name,
            "source": GEOMETRY_SOURCE,
        },
        "geometry": geometry,
    });
    neo.run(
        cypher(
            "MATCH (a:Area {scheme:$scheme, code:$code})
             SET a.geometrySource=$src, a.geometryGeojson=$geom,
                 a.centroid=point({latitude:$lat, longitude:$lon}),
                 a.bbox_min_lat=$minlat, a.bbox_max_lat=$maxlat,
                 a.bbox_min_lon=$minlon, a.bbox_max_lon=$maxlon",
        )
        .param("scheme", scheme)
        .param("code", code)
        .param("src", GEOMETRY_SOURCE)
        .param("geom", feature.to_string())
        .param("lat", cen_lat)
        .param("lon", cen_lon)
        .param("minlat", min_lat)
        .param("maxlat", max_lat)
        .param("minlon", min_lon)
        .param("maxlon", max_lon),
    )
    .await
}

async fn attach_geometry(neo: &Sink) -> Result<()> {
    let admin0: serde_json::Value = serde_json::from_str(NE_ADMIN0)?;
    let admin1: serde_json::Value = serde_json::from_str(NE_ADMIN1)?;
    let mut attached = 0i64;
    let mut skipped_junk = 0i64;

    // Country MX — single feature; use bbox centroid (NE admin-0 has no lat/lon prop).
    if let Some(feat) = admin0
        .get("features")
        .and_then(|f| f.as_array())
        .and_then(|a| a.first())
    {
        if let Some(geom) = feat.get("geometry") {
            let (min_lat, max_lat, min_lon, max_lon) = bbox(geom).unwrap_or((0.0, 0.0, 0.0, 0.0));
            let cen_lat = (min_lat + max_lat) / 2.0;
            let cen_lon = (min_lon + max_lon) / 2.0;
            set_geometry(neo, ISO_COUNTRY, "MX", "Mexico", geom, cen_lat, cen_lon).await?;
            attached += 1;
        }
    }

    // States — iterate, normalize ISO code, attach to the matching :Area.
    if let Some(features) = admin1.get("features").and_then(|f| f.as_array()) {
        for feat in features {
            let props = feat.get("properties").cloned().unwrap_or_default();
            let iso_raw = props
                .get("iso_3166_2")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let Some(iso) = iso_code_norm(iso_raw) else {
                skipped_junk += 1;
                tracing::debug!(iso = iso_raw, "skipping NE junk ISO code");
                continue;
            };
            let geom = feat.get("geometry").cloned().unwrap_or_default();
            let cen_lat = props
                .get("latitude")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0);
            let cen_lon = props
                .get("longitude")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0);
            // Prefer NE's `name`; fall back to ISO map's canonical name.
            let ne_name = props.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let canonical_name = ISO_MX_STATES
                .iter()
                .find(|(_, c, _)| *c == iso)
                .map(|(_, _, n)| *n)
                .unwrap_or(ne_name);
            set_geometry(
                neo,
                ISO_SUBDIV,
                &iso,
                canonical_name,
                &geom,
                cen_lat,
                cen_lon,
            )
            .await?;
            attached += 1;
        }
    }

    let g_geom = neo
        .scalar_i64(
            "MATCH (a:Area) WHERE a.geometryGeojson IS NOT NULL RETURN count(a) AS c",
            "c",
        )
        .await?;
    tracing::info!(
        attached,
        skipped_junk,
        graph_with_geometry = g_geom,
        source = GEOMETRY_SOURCE,
        "attached geometry to :Area"
    );
    Ok(())
}

async fn upsert_iso_area(neo: &Sink, scheme: &str, code: &str, name: &str) -> Result<()> {
    let q = cypher(
        "MERGE (a:Area {scheme:$scheme, code:$code})
         ON CREATE SET a.areaId=$id, a.createdAt=datetime(),
                       a.createdBy=$by
         SET a.name=$name,
             a.updatedAt=datetime(), a.updatedBy=$by",
    )
    .param("id", Ulid::new().to_string())
    .param("by", super::users::DATASET_OWNER_USER_ID)
    .param("scheme", scheme)
    .param("code", code)
    .param("name", name);
    neo.run(q).await
}

async fn ensure_constraints(neo: &Sink) -> Result<()> {
    // F0-02: `:Area` keyed on the natural composite (scheme, code); no
    // legacy provenance properties retained.
    // (Drop pre-F0-02 conflicts: a non-unique index with the same name
    // existed in earlier runs.)
    let _ = neo
        .run(cypher("DROP INDEX area_scheme_code IF EXISTS"))
        .await;
    for stmt in [
        "CREATE CONSTRAINT area_scheme_code_unique IF NOT EXISTS \
         FOR (a:Area) REQUIRE (a.scheme, a.code) IS UNIQUE",
        "CREATE CONSTRAINT area_id IF NOT EXISTS FOR (a:Area) REQUIRE a.areaId IS UNIQUE",
    ] {
        neo.run(cypher(stmt)).await?;
    }
    Ok(())
}

async fn validate(src: &Source, neo: &Sink, n_tokens: i64, wired: i64) -> Result<()> {
    let mut ok = true;
    let mut fail = |cond: bool, msg: &str| {
        if !cond {
            ok = false;
            tracing::error!("validation: {msg}");
        }
    };

    let g_verbatim = neo
        .scalar_i64(
            &format!("MATCH (a:Area {{scheme:'{SCHEME}'}}) RETURN count(a) AS c"),
            "c",
        )
        .await?;
    let g_iso_country = neo
        .scalar_i64(
            &format!("MATCH (a:Area {{scheme:'{ISO_COUNTRY}'}}) RETURN count(a) AS c"),
            "c",
        )
        .await?;
    let g_iso_subdiv = neo
        .scalar_i64(
            &format!("MATCH (a:Area {{scheme:'{ISO_SUBDIV}'}}) RETURN count(a) AS c"),
            "c",
        )
        .await?;
    let g_edges = neo
        .scalar_i64("MATCH ()-[r:OCCURS_IN]->() RETURN count(r) AS c", "c")
        .await?;
    let g_same_as = neo
        .scalar_i64("MATCH ()-[r:SAME_AS]->() RETURN count(r) AS c", "c")
        .await?;
    let g_within = neo
        .scalar_i64("MATCH ()-[r:WITHIN]->() RETURN count(r) AS c", "c")
        .await?;
    let g_geom = neo
        .scalar_i64(
            "MATCH (a:Area) WHERE a.geometryGeojson IS NOT NULL RETURN count(a) AS c",
            "c",
        )
        .await?;
    let src_with_dist = src
        .scalar_i64(
            "SELECT COUNT(*) FROM `_specie` WHERE Distribution IS NOT NULL AND Distribution <> ''",
        )
        .await?;
    let iso_expected = ISO_MX_STATES.len() as i64;

    tracing::info!(
        verbatim = g_verbatim,
        iso_country = g_iso_country,
        iso_subdiv = g_iso_subdiv,
        distinct_tokens = n_tokens,
        "area inventory"
    );
    tracing::info!(
        graph_edges = g_edges,
        wired_pass = wired,
        source_species_with_dist = src_with_dist,
        "OCCURS_IN count"
    );
    tracing::info!(
        same_as = g_same_as,
        within = g_within,
        unmapped_verbatim = g_verbatim - g_same_as,
        "crosswalk + hierarchy"
    );

    fail(
        g_verbatim == n_tokens,
        "verbatim area count != distinct tokens",
    );
    fail(
        g_iso_subdiv == iso_expected,
        "iso subdivision count != ISO_MX_STATES len",
    );
    fail(g_iso_country == 1, "missing :Area for country MX");
    fail(g_edges == wired, "OCCURS_IN count != wired (sanity)");
    fail(g_same_as <= iso_expected, "SAME_AS exceeds ISO map size");
    fail(
        g_within == iso_expected,
        "WITHIN count != ISO_MX_STATES len",
    );
    // Geometry covers the country + every ISO subdivision (33 total).
    fail(
        g_geom == iso_expected + 1,
        "geometry-bearing :Area count != iso subdivisions + 1 (country)",
    );
    tracing::info!(graph_with_geometry = g_geom, "geometry");

    if ok {
        tracing::info!("distribution validation: PASS");
        Ok(())
    } else {
        anyhow::bail!("distribution validation FAILED — see errors above");
    }
}
