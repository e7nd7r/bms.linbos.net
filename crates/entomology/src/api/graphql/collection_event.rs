//! `CollectionEvent` GraphQL object (entomology). Scalar fields + the forward
//! `locality` edge (loader-backed).

use async_graphql::dataloader::DataLoader;
use async_graphql::{ComplexObject, Context, Result, SimpleObject, ID};

use super::loaders::LocalityByCollectionEventIdLoader;
use super::locality::LocalityObject;
use super::support::encode_id;
use crate::domain::collection_event::CollectionEvent;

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
}
