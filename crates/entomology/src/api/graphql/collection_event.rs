//! `CollectionEvent` GraphQL object (entomology). Scalar fields + the forward
//! `locality` edge (loader-backed).

use async_graphql::dataloader::DataLoader;
use async_graphql::{ComplexObject, Context, InputObject, Result, SimpleObject, ID};

use bms_core::api::graphql::Agent;

use super::loaders::{CollectedByByCollectionEventIdLoader, LocalityByCollectionEventIdLoader};
use super::locality::LocalityObject;
use super::support::{decode_agent_id, encode_id};
use crate::domain::collection_event::CollectionEvent;
use crate::repositories::collection_event::CollectionEventQuery as CeRepoQuery;

pub const COLLECTION_EVENT_PREFIX: &str = "collection_event_";

#[derive(SimpleObject)]
#[graphql(complex, name = "CollectionEvent")]
pub struct CollectionEventObject {
    pub id: ID,
    pub collection_code: String,
    pub method: Option<String>,
    pub site: Option<String>,
    pub date_collected: Option<String>,
    pub x_coordinate: Option<String>,
    pub y_coordinate: Option<String>,
    #[graphql(skip)]
    collection_id: String,
}

impl From<CollectionEvent> for CollectionEventObject {
    fn from(c: CollectionEvent) -> Self {
        Self {
            id: encode_id(COLLECTION_EVENT_PREFIX, &c.collection_id),
            collection_code: c.collection_code,
            method: c.method,
            site: c.site,
            date_collected: c.date_collected,
            x_coordinate: c.x_coordinate,
            y_coordinate: c.y_coordinate,
            collection_id: c.collection_id,
        }
    }
}

#[ComplexObject]
impl CollectionEventObject {
    /// The locality this event occurred at (`AT_LOCALITY`).
    async fn locality(&self, ctx: &Context<'_>) -> Result<Option<LocalityObject>> {
        let loader = ctx.data_unchecked::<DataLoader<LocalityByCollectionEventIdLoader>>();
        Ok(loader
            .load_one(self.collection_id.clone())
            .await
            .map_err(super::loader_err)?
            .map(LocalityObject::from))
    }

    /// The agents who collected at this event (`COLLECTED_BY` → core `Agent`).
    async fn collected_by(&self, ctx: &Context<'_>) -> Result<Vec<Agent>> {
        let loader = ctx.data_unchecked::<DataLoader<CollectedByByCollectionEventIdLoader>>();
        Ok(loader
            .load_one(self.collection_id.clone())
            .await
            .map_err(super::loader_err)?
            .unwrap_or_default()
            .into_iter()
            .map(Agent::from)
            .collect())
    }
}

/// Collection-event list filter. `collectedBy` is the reverse-access path to the
/// forward `collectedBy` edge.
#[derive(InputObject, Default)]
pub struct CollectionEventFilter {
    pub code: Option<bms_core::api::graphql::species::StringFilter>,
    /// An `Agent` global id (`person_`/`group_`) — events this agent collected.
    pub collected_by: Option<ID>,
}

impl CollectionEventFilter {
    pub fn to_repo(&self) -> Result<CeRepoQuery> {
        let collected_by = match &self.collected_by {
            Some(id) => Some(decode_agent_id(id)?),
            None => None,
        };
        Ok(CeRepoQuery {
            code_eq: self.code.as_ref().and_then(|f| f.eq.clone()),
            collected_by,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_decodes_group_collector() {
        let f = CollectionEventFilter {
            collected_by: Some(ID("group_01G".into())),
            ..Default::default()
        };
        let repo = f.to_repo().unwrap();
        assert_eq!(repo.collected_by.as_deref(), Some("01G"));
    }

    #[test]
    fn filter_rejects_non_agent_collector() {
        let f = CollectionEventFilter {
            collected_by: Some(ID("organization_01O".into())),
            ..Default::default()
        };
        assert!(f.to_repo().is_err());
    }
}
