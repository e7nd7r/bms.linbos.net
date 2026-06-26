//! Request-scoped DataLoaders for entomology forward edges (DES-004 §8).
//! Attached per request alongside the core loaders.

use std::collections::HashMap;
use std::sync::Arc;

use async_graphql::dataloader::{DataLoader, Loader};
use async_graphql::Request;
use bms_core::domain::people::{Agent, Organization};
use bms_core::domain::taxon::Species;
use neo4rs::Graph;

use crate::domain::collection_event::CollectionEvent;
use crate::domain::locality::Locality;
use crate::repositories::collection_event::CollectionEventRepo;
use crate::repositories::specimen::SpecimenRepo;

/// `Specimen.collectionEvent` (forward 1:1, `FROM_COLLECTION`).
pub struct CollectionEventBySpecimenIdLoader {
    graph: Graph,
}

impl Loader<String> for CollectionEventBySpecimenIdLoader {
    type Value = CollectionEvent;
    type Error = Arc<anyhow::Error>;

    async fn load(&self, keys: &[String]) -> Result<HashMap<String, Self::Value>, Self::Error> {
        SpecimenRepo::new(&self.graph)
            .collection_events_by_specimen_ids(keys)
            .await
            .map_err(Arc::new)
    }
}

/// `Specimen.species` (forward, via the current determination's taxon).
pub struct SpeciesBySpecimenIdLoader {
    graph: Graph,
}

impl Loader<String> for SpeciesBySpecimenIdLoader {
    type Value = Species;
    type Error = Arc<anyhow::Error>;

    async fn load(&self, keys: &[String]) -> Result<HashMap<String, Self::Value>, Self::Error> {
        SpecimenRepo::new(&self.graph)
            .species_by_specimen_ids(keys)
            .await
            .map_err(Arc::new)
    }
}

/// `Specimen.preparedBy` (forward, `PREPARED_BY` → core `:Agent`).
pub struct PreparedByBySpecimenIdLoader {
    graph: Graph,
}

impl Loader<String> for PreparedByBySpecimenIdLoader {
    type Value = Vec<Agent>;
    type Error = Arc<anyhow::Error>;

    async fn load(&self, keys: &[String]) -> Result<HashMap<String, Self::Value>, Self::Error> {
        SpecimenRepo::new(&self.graph)
            .prepared_by_by_specimen_ids(keys)
            .await
            .map_err(Arc::new)
    }
}

/// `Specimen.depositedAt` (forward 1:1, `DEPOSITED_AT` → core `:Organization`).
pub struct DepositedAtBySpecimenIdLoader {
    graph: Graph,
}

impl Loader<String> for DepositedAtBySpecimenIdLoader {
    type Value = Organization;
    type Error = Arc<anyhow::Error>;

    async fn load(&self, keys: &[String]) -> Result<HashMap<String, Self::Value>, Self::Error> {
        SpecimenRepo::new(&self.graph)
            .deposited_at_by_specimen_ids(keys)
            .await
            .map_err(Arc::new)
    }
}

/// `CollectionEvent.collectedBy` (forward, `COLLECTED_BY` → core `:Agent`).
pub struct CollectedByByCollectionEventIdLoader {
    graph: Graph,
}

impl Loader<String> for CollectedByByCollectionEventIdLoader {
    type Value = Vec<Agent>;
    type Error = Arc<anyhow::Error>;

    async fn load(&self, keys: &[String]) -> Result<HashMap<String, Self::Value>, Self::Error> {
        CollectionEventRepo::new(&self.graph)
            .collected_by_by_collection_event_ids(keys)
            .await
            .map_err(Arc::new)
    }
}

/// `CollectionEvent.locality` (forward 1:1, `AT_LOCALITY`).
pub struct LocalityByCollectionEventIdLoader {
    graph: Graph,
}

impl Loader<String> for LocalityByCollectionEventIdLoader {
    type Value = Locality;
    type Error = Arc<anyhow::Error>;

    async fn load(&self, keys: &[String]) -> Result<HashMap<String, Self::Value>, Self::Error> {
        CollectionEventRepo::new(&self.graph)
            .localities_by_collection_event_ids(keys)
            .await
            .map_err(Arc::new)
    }
}

/// Attach the entomology loaders to a GraphQL request (per request, no cache).
pub fn attach(request: Request, graph: &Graph) -> Request {
    request
        .data(DataLoader::new(
            CollectionEventBySpecimenIdLoader {
                graph: graph.clone(),
            },
            tokio::spawn,
        ))
        .data(DataLoader::new(
            SpeciesBySpecimenIdLoader {
                graph: graph.clone(),
            },
            tokio::spawn,
        ))
        .data(DataLoader::new(
            LocalityByCollectionEventIdLoader {
                graph: graph.clone(),
            },
            tokio::spawn,
        ))
        .data(DataLoader::new(
            PreparedByBySpecimenIdLoader {
                graph: graph.clone(),
            },
            tokio::spawn,
        ))
        .data(DataLoader::new(
            DepositedAtBySpecimenIdLoader {
                graph: graph.clone(),
            },
            tokio::spawn,
        ))
        .data(DataLoader::new(
            CollectedByByCollectionEventIdLoader {
                graph: graph.clone(),
            },
            tokio::spawn,
        ))
}
