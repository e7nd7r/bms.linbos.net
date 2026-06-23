//! Species browse GraphQL surface (DES-004 §17, core-only slice F3-01).
//!
//! `Query.species(id)` / `Query.speciesList(filter, …)` over `:Taxon:Species`,
//! returning the core `Species` type with its `images` / `determinations`
//! connections (DataLoader-backed, DES-004 §8). `Species` is a
//! `#[graphql(complex)]` `SimpleObject` so `bms-entomology` can graft
//! `Species.entomology` onto it via `#[ComplexObject]` in F3-02 without
//! `bms-core` ever naming an entomology type.
//!
//! Deferred to later F3 slices: the `Node` interface + `Query.node(id)`, the
//! `parent`/`acceptedName`/`synonyms` taxon traversals, audit (`createdBy`…)
//! fields, the full `StringFilter` operator set + `AND`/`OR`/`NOT` + `inSubtree`,
//! typed sort, and the presigned `Image.url(size)` (media / F4).

use async_graphql::connection::{Connection, Edge, EmptyFields};
use async_graphql::dataloader::DataLoader;
use async_graphql::{
    ComplexObject, Context, InputObject, Object, OutputType, Result, SimpleObject, ID,
};
use neo4rs::Graph;

use super::loaders::{
    DeterminationsByTaxonIdLoader, DeterminedByByDeterminationIdLoader, ImagesByTaxonIdLoader,
};
use super::people::Agent;
use crate::api::auth::{authenticated, coded_error, codes};
use crate::domain::determination::Determination;
use crate::domain::media::Image;
use crate::domain::taxon::{Species, TaxonRank, TaxonomicStatus};
use crate::repositories::taxon::{SpeciesQuery as SpeciesRepoQuery, SpeciesRepo};

const SPECIES_PREFIX: &str = "species_";
const IMAGE_PREFIX: &str = "image_";
const DETERMINATION_PREFIX: &str = "determination_";

const DEFAULT_PAGE: i32 = 20;
const DEFAULT_IMAGE_PAGE: i32 = 5;
const MAX_PAGE: i32 = 100;

// --- GraphQL objects -------------------------------------------------------

/// A species (a `:Taxon` at rank `SPECIES`). Core fields only; `entomology`
/// (specimens etc.) is grafted on by `bms-entomology` in F3-02.
#[derive(SimpleObject)]
#[graphql(complex, name = "Species")]
pub struct SpeciesObject {
    /// Type-prefixed global id (`species_<ulid>`).
    pub id: ID,
    /// Curator-facing researcher code.
    pub taxon_code: String,
    pub scientific_name: String,
    pub canonical_name: Option<String>,
    pub authorship: Option<String>,
    pub rank: TaxonRank,
    pub status: TaxonomicStatus,
    /// Bare ULID, kept for loader keys; not exposed in the schema.
    #[graphql(skip)]
    taxon_id: String,
}

impl From<Species> for SpeciesObject {
    fn from(s: Species) -> Self {
        Self {
            id: ID(format!("{SPECIES_PREFIX}{}", s.taxon_id)),
            taxon_code: s.taxon_code,
            scientific_name: s.scientific_name,
            canonical_name: s.canonical_name,
            authorship: s.authorship,
            rank: s.rank,
            status: s.status,
            taxon_id: s.taxon_id,
        }
    }
}

#[ComplexObject]
impl SpeciesObject {
    /// Images depicting this taxon (DES-004 §17). Batched across a page via
    /// `ImagesByTaxonIdLoader`, then paginated in memory (small per taxon).
    async fn images(
        &self,
        ctx: &Context<'_>,
        first: Option<i32>,
        after: Option<String>,
    ) -> Result<Connection<String, ImageObject, EmptyFields, EmptyFields>> {
        let loader = ctx.data_unchecked::<DataLoader<ImagesByTaxonIdLoader>>();
        let images = loader
            .load_one(self.taxon_id.clone())
            .await
            .map_err(loader_err)?
            .unwrap_or_default();
        paginate(
            images.into_iter().map(ImageObject::from).collect(),
            first,
            after,
            DEFAULT_IMAGE_PAGE,
        )
    }

    /// Determinations of this taxon (identification events, DES-004 §17).
    async fn determinations(
        &self,
        ctx: &Context<'_>,
        first: Option<i32>,
        after: Option<String>,
    ) -> Result<Connection<String, DeterminationObject, EmptyFields, EmptyFields>> {
        let loader = ctx.data_unchecked::<DataLoader<DeterminationsByTaxonIdLoader>>();
        let dets = loader
            .load_one(self.taxon_id.clone())
            .await
            .map_err(loader_err)?
            .unwrap_or_default();
        paginate(
            dets.into_iter().map(DeterminationObject::from).collect(),
            first,
            after,
            DEFAULT_PAGE,
        )
    }
}

/// An image depicting a taxon. `url(size)` (presigned) lands with media (F4).
#[derive(SimpleObject)]
#[graphql(name = "Image")]
pub struct ImageObject {
    pub id: ID,
    pub mime: Option<String>,
    pub bytes: Option<i64>,
    pub notes: Option<String>,
}

impl From<Image> for ImageObject {
    fn from(i: Image) -> Self {
        Self {
            id: ID(format!("{IMAGE_PREFIX}{}", i.media_id)),
            mime: i.mime,
            bytes: i.bytes,
            notes: i.notes,
        }
    }
}

/// An identification event. The `determinedBy` edge (who identified it) is a
/// core `Agent` (Person | Group); `ofTaxon` lands in a later slice.
#[derive(SimpleObject)]
#[graphql(complex, name = "Determination")]
pub struct DeterminationObject {
    pub id: ID,
    pub date: Option<String>,
    pub current: bool,
    /// Bare ULID, kept for the `determinedBy` loader key; not in the schema.
    #[graphql(skip)]
    determination_id: String,
}

impl From<Determination> for DeterminationObject {
    fn from(d: Determination) -> Self {
        Self {
            id: ID(format!("{DETERMINATION_PREFIX}{}", d.determination_id)),
            date: d.date,
            current: d.current,
            determination_id: d.determination_id,
        }
    }
}

#[ComplexObject]
impl DeterminationObject {
    /// The agent who made this identification (`DETERMINED_BY` → `:Agent`).
    async fn determined_by(&self, ctx: &Context<'_>) -> Result<Option<Agent>> {
        let loader = ctx.data_unchecked::<DataLoader<DeterminedByByDeterminationIdLoader>>();
        Ok(loader
            .load_one(self.determination_id.clone())
            .await
            .map_err(loader_err)?
            .map(Agent::from))
    }
}

// --- Filters ---------------------------------------------------------------

/// String match operators (DES-004 §4). F3-01 honours `eq` + `contains`
/// (case-insensitive); the full operator set is a later refinement.
#[derive(InputObject, Default)]
pub struct StringFilter {
    pub eq: Option<String>,
    pub contains: Option<String>,
}

/// Species list filter (DES-004 §17). F3-01 subset: name (`contains`), `code`
/// (`eq`), `status`. `rank`/`hasImages`/`inSubtree`/`AND`/`OR`/`NOT` deferred.
#[derive(InputObject, Default)]
pub struct SpeciesFilter {
    pub scientific_name: Option<StringFilter>,
    pub code: Option<StringFilter>,
    pub status: Option<TaxonomicStatus>,
}

impl SpeciesFilter {
    fn to_repo(&self) -> SpeciesRepoQuery {
        SpeciesRepoQuery {
            name_contains: self
                .scientific_name
                .as_ref()
                .and_then(|f| f.contains.clone()),
            code_eq: self.code.as_ref().and_then(|f| f.eq.clone()),
            status_eq: self.status.map(|s| s.as_stored().to_string()),
        }
    }
}

impl TaxonomicStatus {
    fn as_stored(self) -> &'static str {
        match self {
            TaxonomicStatus::Accepted => "accepted",
            TaxonomicStatus::Synonym => "synonym",
        }
    }
}

// --- Query fragment --------------------------------------------------------

/// Species browse queries; merged into the root `Query` via `CoreQuery`.
#[derive(Default)]
pub struct SpeciesQuery;

#[Object]
impl SpeciesQuery {
    /// Fetch one species by global id (`species_<ulid>`). Any authenticated role
    /// (DES-007 §Enforcement — only `capabilities` is public).
    #[graphql(guard = "authenticated()")]
    async fn species(&self, ctx: &Context<'_>, id: ID) -> Result<Option<SpeciesObject>> {
        let taxon_id = decode_id(&id, SPECIES_PREFIX)?;
        Ok(SpeciesRepo::new(graph(ctx)?)
            .find_by_id(&taxon_id)
            .await
            .map_err(internal)?
            .map(SpeciesObject::from))
    }

    /// Paginated species list (Relay forward pagination, DES-004 §3). Any
    /// authenticated role.
    #[graphql(guard = "authenticated()")]
    async fn species_list(
        &self,
        ctx: &Context<'_>,
        filter: Option<SpeciesFilter>,
        first: Option<i32>,
        after: Option<String>,
    ) -> Result<Connection<String, SpeciesObject, EmptyFields, EmptyFields>> {
        let limit = first.unwrap_or(DEFAULT_PAGE).clamp(1, MAX_PAGE) as i64;
        let start = decode_offset(after.as_deref())?;
        let repo_query = filter.unwrap_or_default().to_repo();

        let (species, total) = SpeciesRepo::new(graph(ctx)?)
            .list_page(&repo_query, limit, start)
            .await
            .map_err(internal)?;

        let has_next = start + (species.len() as i64) < total;
        let mut conn = Connection::new(start > 0, has_next);
        for (i, s) in species.into_iter().enumerate() {
            conn.edges.push(Edge::new(
                (start + i as i64).to_string(),
                SpeciesObject::from(s),
            ));
        }
        Ok(conn)
    }
}

// --- helpers ---------------------------------------------------------------

fn graph<'a>(ctx: &Context<'a>) -> Result<&'a Graph> {
    ctx.data::<Graph>()
        .map_err(|_| coded_error("INTERNAL", "database unavailable"))
}

/// Strip a type prefix off a global id, erroring if it doesn't match.
fn decode_id(id: &ID, prefix: &str) -> Result<String> {
    id.as_str()
        .strip_prefix(prefix)
        .map(str::to_owned)
        .ok_or_else(|| coded_error(codes::NOT_FOUND, "not a valid id for this type"))
}

/// Decode a forward cursor (an absolute offset) into the next start index.
fn decode_offset(after: Option<&str>) -> Result<i64> {
    match after {
        Some(c) => Ok(c
            .parse::<i64>()
            .map_err(|_| coded_error(codes::NOT_FOUND, "invalid cursor"))?
            + 1),
        None => Ok(0),
    }
}

/// Paginate an already-loaded vector into a forward Relay connection, using the
/// element index as the opaque cursor.
fn paginate<T: OutputType>(
    items: Vec<T>,
    first: Option<i32>,
    after: Option<String>,
    default_size: i32,
) -> Result<Connection<String, T, EmptyFields, EmptyFields>> {
    let limit = first.unwrap_or(default_size).clamp(1, MAX_PAGE) as usize;
    let start = decode_offset(after.as_deref())? as usize;
    let total = items.len();
    let has_next = start + limit < total;
    let mut conn = Connection::new(start > 0, has_next);
    for (i, item) in items.into_iter().enumerate().skip(start).take(limit) {
        conn.edges.push(Edge::new(i.to_string(), item));
    }
    Ok(conn)
}

/// Map a repository error to an opaque GraphQL error (no internal leakage).
fn internal(e: anyhow::Error) -> async_graphql::Error {
    tracing::error!(error = ?e, "species repository error");
    coded_error("INTERNAL", "internal error")
}

/// Map a DataLoader error (`Arc<anyhow::Error>`) to an opaque GraphQL error.
fn loader_err(e: std::sync::Arc<anyhow::Error>) -> async_graphql::Error {
    tracing::error!(error = ?e, "dataloader error");
    coded_error("INTERNAL", "internal error")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_prefix_round_trips() {
        let obj = SpeciesObject::from(Species {
            taxon_id: "01HMQ4F0SPECIES0000000000".into(),
            taxon_code: "CER-001".into(),
            scientific_name: "Cerambyx cerdo".into(),
            canonical_name: Some("Cerambyx cerdo".into()),
            authorship: Some("Linnaeus, 1758".into()),
            rank: TaxonRank::Species,
            status: TaxonomicStatus::Accepted,
        });
        assert_eq!(obj.id.as_str(), "species_01HMQ4F0SPECIES0000000000");
        let decoded = decode_id(&obj.id, SPECIES_PREFIX).unwrap();
        assert_eq!(decoded, "01HMQ4F0SPECIES0000000000");
        // Wrong prefix is rejected.
        assert!(decode_id(&ID("specimen_01X".into()), SPECIES_PREFIX).is_err());
    }

    #[test]
    fn filter_maps_to_repo_query() {
        let f = SpeciesFilter {
            scientific_name: Some(StringFilter {
                contains: Some("cerambyx".into()),
                eq: None,
            }),
            code: Some(StringFilter {
                eq: Some("CER-001".into()),
                contains: None,
            }),
            status: Some(TaxonomicStatus::Accepted),
        };
        let r = f.to_repo();
        assert_eq!(r.name_contains.as_deref(), Some("cerambyx"));
        assert_eq!(r.code_eq.as_deref(), Some("CER-001"));
        assert_eq!(r.status_eq.as_deref(), Some("accepted"));
    }

    #[test]
    fn cursor_offsets_advance() {
        assert_eq!(decode_offset(None).unwrap(), 0);
        assert_eq!(decode_offset(Some("0")).unwrap(), 1);
        assert_eq!(decode_offset(Some("19")).unwrap(), 20);
        assert!(decode_offset(Some("notanumber")).is_err());
    }

    #[test]
    fn paginate_slices_and_cursors() {
        let conn = paginate(vec![1, 2, 3, 4, 5], Some(2), None, 20).unwrap();
        assert_eq!(conn.edges.len(), 2);
        assert_eq!(conn.edges[0].cursor, "0");
        assert_eq!(conn.edges[1].cursor, "1");

        // Second page via the last cursor of the first page.
        let conn2 = paginate(vec![1, 2, 3, 4, 5], Some(2), Some("1".into()), 20).unwrap();
        assert_eq!(conn2.edges.len(), 2);
        assert_eq!(conn2.edges[0].cursor, "2");

        // Last partial page.
        let conn3 = paginate(vec![1, 2, 3, 4, 5], Some(2), Some("3".into()), 20).unwrap();
        assert_eq!(conn3.edges.len(), 1);
        assert_eq!(conn3.edges[0].cursor, "4");
    }
}
