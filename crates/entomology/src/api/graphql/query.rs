//! `EntomologyQuery` — the entomology root-`Query` fragment (top-level browse).
//! Composed into the schema's root `Query` via `MergedObject` in the app crate
//! (DES-004 §2). All fields require an authenticated caller (VIEWER+).

use async_graphql::connection::{Connection, EmptyFields};
use async_graphql::{Context, Object, Result, ID};

use bms_core::api::auth::authenticated;

use super::collection_event::{
    CollectionEventFilter, CollectionEventObject, COLLECTION_EVENT_PREFIX,
};
use super::locality::{LocalityObject, LOCALITY_PREFIX};
use super::specimen::{SpecimenFilter, SpecimenObject, SPECIMEN_PREFIX};
use super::support::{clamp_limit, connection_from_page, decode_id, decode_offset};
use super::{graph, internal};
use crate::repositories::collection_event::CollectionEventRepo;
use crate::repositories::locality::{LocalityQuery as LocalityRepoQuery, LocalityRepo};
use crate::repositories::specimen::SpecimenRepo;

#[derive(Default)]
pub struct EntomologyQuery;

#[Object]
impl EntomologyQuery {
    /// Fetch one specimen by global id (`specimen_<ulid>`).
    #[graphql(guard = "authenticated()")]
    async fn specimen(&self, ctx: &Context<'_>, id: ID) -> Result<Option<SpecimenObject>> {
        let sid = decode_id(&id, SPECIMEN_PREFIX)?;
        Ok(SpecimenRepo::new(graph(ctx)?)
            .find_by_id(&sid)
            .await
            .map_err(internal)?
            .map(SpecimenObject::from))
    }

    /// Paginated specimen list. `filter.inTaxon` scopes to a species' specimens
    /// (the reverse-access path replacing the dropped `Species.entomology`).
    #[graphql(guard = "authenticated()")]
    async fn specimen_list(
        &self,
        ctx: &Context<'_>,
        filter: Option<SpecimenFilter>,
        first: Option<i32>,
        after: Option<String>,
    ) -> Result<Connection<String, SpecimenObject, EmptyFields, EmptyFields>> {
        let limit = clamp_limit(first);
        let start = decode_offset(after.as_deref())?;
        let repo_query = filter.unwrap_or_default().to_repo()?;
        let (rows, has_more) = SpecimenRepo::new(graph(ctx)?)
            .list_page(&repo_query, limit, start)
            .await
            .map_err(internal)?;
        Ok(connection_from_page(
            rows.into_iter().map(SpecimenObject::from).collect(),
            start,
            has_more,
        ))
    }

    /// Fetch one collection event by global id.
    #[graphql(guard = "authenticated()")]
    async fn collection_event(
        &self,
        ctx: &Context<'_>,
        id: ID,
    ) -> Result<Option<CollectionEventObject>> {
        let cid = decode_id(&id, COLLECTION_EVENT_PREFIX)?;
        Ok(CollectionEventRepo::new(graph(ctx)?)
            .find_by_id(&cid)
            .await
            .map_err(internal)?
            .map(CollectionEventObject::from))
    }

    /// Paginated collection-event list. `filter.collectedBy` scopes to events a
    /// given agent collected (reverse access to the `collectedBy` edge).
    #[graphql(guard = "authenticated()")]
    async fn collection_event_list(
        &self,
        ctx: &Context<'_>,
        filter: Option<CollectionEventFilter>,
        first: Option<i32>,
        after: Option<String>,
    ) -> Result<Connection<String, CollectionEventObject, EmptyFields, EmptyFields>> {
        let limit = clamp_limit(first);
        let start = decode_offset(after.as_deref())?;
        let repo_query = filter.unwrap_or_default().to_repo()?;
        let (rows, has_more) = CollectionEventRepo::new(graph(ctx)?)
            .list_page(&repo_query, limit, start)
            .await
            .map_err(internal)?;
        Ok(connection_from_page(
            rows.into_iter().map(CollectionEventObject::from).collect(),
            start,
            has_more,
        ))
    }

    /// Fetch one locality by global id.
    #[graphql(guard = "authenticated()")]
    async fn locality(&self, ctx: &Context<'_>, id: ID) -> Result<Option<LocalityObject>> {
        let lid = decode_id(&id, LOCALITY_PREFIX)?;
        Ok(LocalityRepo::new(graph(ctx)?)
            .find_by_id(&lid)
            .await
            .map_err(internal)?
            .map(LocalityObject::from))
    }

    /// Paginated locality list (small set; supports a name `contains` filter).
    #[graphql(guard = "authenticated()")]
    async fn locality_list(
        &self,
        ctx: &Context<'_>,
        name_contains: Option<String>,
        first: Option<i32>,
        after: Option<String>,
    ) -> Result<Connection<String, LocalityObject, EmptyFields, EmptyFields>> {
        let limit = clamp_limit(first);
        let start = decode_offset(after.as_deref())?;
        let repo_query = LocalityRepoQuery {
            name_contains,
            ..Default::default()
        };
        let (rows, has_more) = LocalityRepo::new(graph(ctx)?)
            .list_page(&repo_query, limit, start)
            .await
            .map_err(internal)?;
        Ok(connection_from_page(
            rows.into_iter().map(LocalityObject::from).collect(),
            start,
            has_more,
        ))
    }
}
