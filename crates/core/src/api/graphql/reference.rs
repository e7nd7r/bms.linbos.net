//! Reference / bibliography browse GraphQL surface (DES-004 §17, core slice
//! F3-05). `Reference` type + `reference(id)` / `referenceList` (VIEWER+), plus
//! the `cites` nested edge — the species a reference cites, via the reverse of
//! `(:Species)-[:CITED_IN]->(:Reference)` (DataLoader-backed, DES-004 §8).
//!
//! References carry no researcher code in v1, so the type-prefixed `id` is the
//! only handle; every bibliographic field is nullable (legacy records are
//! unevenly populated). `year` is the raw stored string — a typed numeric year
//! and the `cites` filter are later refinements.

use async_graphql::connection::{Connection, Edge, EmptyFields};
use async_graphql::dataloader::DataLoader;
use async_graphql::{Context, InputObject, Object, OutputType, Result, SimpleObject, ID};
use neo4rs::Graph;

use super::loaders::CitedSpeciesByReferenceIdLoader;
use super::species::SpeciesObject;
use super::StringFilter;
use crate::api::auth::{authenticated, coded_error, codes};
use crate::domain::reference::Reference;
use crate::repositories::reference::{ReferenceQuery as ReferenceRepoQuery, ReferenceRepo};

const REFERENCE_PREFIX: &str = "reference_";

const DEFAULT_PAGE: i32 = 20;
const DEFAULT_CITES_PAGE: i32 = 20;
const MAX_PAGE: i32 = 100;

// --- objects ---------------------------------------------------------------

/// A bibliographic `:Reference`. Verbatim citation — authorship is the raw
/// `authorVerbatim`/`editorVerbatim` string (no `:Person` parsing in v1).
#[derive(SimpleObject)]
#[graphql(complex, name = "Reference")]
pub struct ReferenceObject {
    /// Type-prefixed global id (`reference_<ulid>`).
    pub id: ID,
    pub reference_type: Option<String>,
    pub title: Option<String>,
    pub author_verbatim: Option<String>,
    pub editor_verbatim: Option<String>,
    /// Raw stored value (usually a bare year; may carry a suffix like `1857a`).
    pub year: Option<String>,
    pub journal_or_edited_book: Option<String>,
    pub volume: Option<String>,
    pub pages: Option<String>,
    pub place_published: Option<String>,
    pub publisher: Option<String>,
    pub url: Option<String>,
    pub family: Option<String>,
    /// Bare ULID, kept for the `cites` loader key; not exposed in the schema.
    #[graphql(skip)]
    reference_id: String,
}

impl From<Reference> for ReferenceObject {
    fn from(r: Reference) -> Self {
        Self {
            id: ID(format!("{REFERENCE_PREFIX}{}", r.reference_id)),
            reference_type: r.reference_type,
            title: r.title,
            author_verbatim: r.author_verbatim,
            editor_verbatim: r.editor_verbatim,
            year: r.year,
            journal_or_edited_book: r.journal_or_edited_book,
            volume: r.volume,
            pages: r.pages,
            place_published: r.place_published,
            publisher: r.publisher,
            url: r.url,
            family: r.family,
            reference_id: r.reference_id,
        }
    }
}

#[async_graphql::ComplexObject]
impl ReferenceObject {
    /// The species this reference cites (reverse of `CITED_IN`). Batched across
    /// a page via the loader, then paginated in memory (few per reference).
    async fn cites(
        &self,
        ctx: &Context<'_>,
        first: Option<i32>,
        after: Option<String>,
    ) -> Result<Connection<String, SpeciesObject, EmptyFields, EmptyFields>> {
        let loader = ctx.data_unchecked::<DataLoader<CitedSpeciesByReferenceIdLoader>>();
        let species = loader
            .load_one(self.reference_id.clone())
            .await
            .map_err(loader_err)?
            .unwrap_or_default();
        paginate(
            species.into_iter().map(SpeciesObject::from).collect(),
            first,
            after,
            DEFAULT_CITES_PAGE,
        )
    }
}

// --- filter ----------------------------------------------------------------

/// Reference list filter (DES-004 §17). F3-05 subset: title (`contains`), exact
/// `year`, `referenceType` (`contains`).
#[derive(InputObject, Default)]
pub struct ReferenceFilter {
    pub title: Option<StringFilter>,
    pub year: Option<String>,
    pub reference_type: Option<StringFilter>,
}

impl ReferenceFilter {
    fn to_repo(&self) -> ReferenceRepoQuery {
        ReferenceRepoQuery {
            title_contains: self.title.as_ref().and_then(|f| f.contains.clone()),
            year_eq: self.year.clone(),
            reference_type_contains: self
                .reference_type
                .as_ref()
                .and_then(|f| f.contains.clone()),
        }
    }
}

// --- query fragment --------------------------------------------------------

/// Reference browse; merged into the root `Query` via `CoreQuery`.
#[derive(Default)]
pub struct ReferenceQuery;

#[Object]
impl ReferenceQuery {
    /// Fetch one reference by global id (`reference_<ulid>`).
    #[graphql(guard = "authenticated()")]
    async fn reference(&self, ctx: &Context<'_>, id: ID) -> Result<Option<ReferenceObject>> {
        let rid = decode_id(&id, REFERENCE_PREFIX)?;
        Ok(ReferenceRepo::new(graph(ctx)?)
            .find_by_id(&rid)
            .await
            .map_err(internal)?
            .map(ReferenceObject::from))
    }

    /// Paginated reference list (forward Relay pagination, DES-004 §3).
    #[graphql(guard = "authenticated()")]
    async fn reference_list(
        &self,
        ctx: &Context<'_>,
        filter: Option<ReferenceFilter>,
        first: Option<i32>,
        after: Option<String>,
    ) -> Result<Connection<String, ReferenceObject, EmptyFields, EmptyFields>> {
        let repo_query = filter.unwrap_or_default().to_repo();
        let limit = first.unwrap_or(DEFAULT_PAGE).clamp(1, MAX_PAGE) as i64;
        let start = decode_offset(after.as_deref())?;
        let (rows, total) = ReferenceRepo::new(graph(ctx)?)
            .list_page(&repo_query, limit, start)
            .await
            .map_err(internal)?;

        let has_next = start + (rows.len() as i64) < total;
        let mut conn = Connection::new(start > 0, has_next);
        for (i, r) in rows.into_iter().enumerate() {
            conn.edges.push(Edge::new(
                (start + i as i64).to_string(),
                ReferenceObject::from(r),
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

fn decode_id(id: &ID, prefix: &str) -> Result<String> {
    id.as_str()
        .strip_prefix(prefix)
        .map(str::to_owned)
        .ok_or_else(|| coded_error(codes::NOT_FOUND, "not a valid id for this type"))
}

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
/// element index as the opaque cursor (matches the `Species` nested edges).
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

fn internal(e: anyhow::Error) -> async_graphql::Error {
    tracing::error!(error = ?e, "reference repository error");
    coded_error("INTERNAL", "internal error")
}

fn loader_err(e: std::sync::Arc<anyhow::Error>) -> async_graphql::Error {
    tracing::error!(error = ?e, "dataloader error");
    coded_error("INTERNAL", "internal error")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_prefix_round_trips() {
        let obj = ReferenceObject::from(Reference {
            reference_id: "01R".into(),
            reference_type: Some("Article".into()),
            title: Some("Cerambycidae of Mexico".into()),
            author_verbatim: Some("Noguera".into()),
            editor_verbatim: None,
            year: Some("2007".into()),
            journal_or_edited_book: None,
            volume: None,
            pages: None,
            place_published: None,
            publisher: None,
            url: None,
            family: Some("Cerambycidae".into()),
        });
        assert_eq!(obj.id.as_str(), "reference_01R");
        assert_eq!(decode_id(&obj.id, REFERENCE_PREFIX).unwrap(), "01R");
        assert!(decode_id(&obj.id, "species_").is_err());
    }

    #[test]
    fn filter_maps_to_repo_query() {
        let f = ReferenceFilter {
            title: Some(StringFilter {
                contains: Some("cerambyc".into()),
                eq: None,
            }),
            year: Some("2007".into()),
            reference_type: Some(StringFilter {
                contains: Some("article".into()),
                eq: None,
            }),
        };
        let r = f.to_repo();
        assert_eq!(r.title_contains.as_deref(), Some("cerambyc"));
        assert_eq!(r.year_eq.as_deref(), Some("2007"));
        assert_eq!(r.reference_type_contains.as_deref(), Some("article"));
    }

    #[test]
    fn paginate_slices_and_cursors() {
        let conn = paginate(vec![1, 2, 3, 4, 5], Some(2), None, 20).unwrap();
        assert_eq!(conn.edges.len(), 2);
        assert_eq!(conn.edges[0].cursor, "0");
        let conn2 = paginate(vec![1, 2, 3, 4, 5], Some(2), Some("1".into()), 20).unwrap();
        assert_eq!(conn2.edges[0].cursor, "2");
    }
}
