//! Request-scoped DataLoaders (DES-004 §8). One loader per edge the resolvers
//! traverse; constructed per request and attached to the GraphQL request data,
//! so there is no cross-request cache. Each batches its distinct keys into a
//! single Cypher round-trip (see the `*_by_taxon_ids` repo methods).

use std::collections::HashMap;
use std::sync::Arc;

use async_graphql::dataloader::{DataLoader, Loader};
use async_graphql::Request;
use neo4rs::Graph;

use crate::domain::determination::Determination;
use crate::domain::media::Media;
use crate::domain::people::Agent;
use crate::domain::taxon::Species;
use crate::repositories::media::MediaRepo;
use crate::repositories::reference::ReferenceRepo;
use crate::repositories::taxon::SpeciesRepo;

/// Reverse loader — a taxon's media (`(:Taxon)<-[:DEPICTED_IN]-(:Media)`).
pub struct ImagesByTaxonIdLoader {
    graph: Graph,
}

impl Loader<String> for ImagesByTaxonIdLoader {
    type Value = Vec<Media>;
    type Error = Arc<anyhow::Error>;

    async fn load(&self, keys: &[String]) -> Result<HashMap<String, Self::Value>, Self::Error> {
        MediaRepo::new(&self.graph)
            .media_by_taxon_ids(keys)
            .await
            .map_err(Arc::new)
    }
}

/// Reverse loader — a taxon's determinations (`:Determination-[:OF_TAXON]->:Taxon`).
pub struct DeterminationsByTaxonIdLoader {
    graph: Graph,
}

impl Loader<String> for DeterminationsByTaxonIdLoader {
    type Value = Vec<Determination>;
    type Error = Arc<anyhow::Error>;

    async fn load(&self, keys: &[String]) -> Result<HashMap<String, Self::Value>, Self::Error> {
        SpeciesRepo::new(&self.graph)
            .determinations_by_taxon_ids(keys)
            .await
            .map_err(Arc::new)
    }
}

/// Forward loader — a determination's determiner (`:Determination-[:DETERMINED_BY]->:Agent`).
pub struct DeterminedByByDeterminationIdLoader {
    graph: Graph,
}

impl Loader<String> for DeterminedByByDeterminationIdLoader {
    type Value = Agent;
    type Error = Arc<anyhow::Error>;

    async fn load(&self, keys: &[String]) -> Result<HashMap<String, Self::Value>, Self::Error> {
        SpeciesRepo::new(&self.graph)
            .determiners_by_determination_ids(keys)
            .await
            .map_err(Arc::new)
    }
}

/// Reverse loader — the species a reference cites
/// (`:Species-[:CITED_IN]->:Reference`), grouped by `referenceId`.
pub struct CitedSpeciesByReferenceIdLoader {
    graph: Graph,
}

impl Loader<String> for CitedSpeciesByReferenceIdLoader {
    type Value = Vec<Species>;
    type Error = Arc<anyhow::Error>;

    async fn load(&self, keys: &[String]) -> Result<HashMap<String, Self::Value>, Self::Error> {
        ReferenceRepo::new(&self.graph)
            .cited_species_by_reference_ids(keys)
            .await
            .map_err(Arc::new)
    }
}

/// Attach all `bms-core` loaders to a GraphQL request. Called by the app's
/// GraphQL handler with the shared Neo4j pool, once per request.
pub fn attach(request: Request, graph: &Graph) -> Request {
    request
        .data(DataLoader::new(
            ImagesByTaxonIdLoader {
                graph: graph.clone(),
            },
            tokio::spawn,
        ))
        .data(DataLoader::new(
            DeterminationsByTaxonIdLoader {
                graph: graph.clone(),
            },
            tokio::spawn,
        ))
        .data(DataLoader::new(
            DeterminedByByDeterminationIdLoader {
                graph: graph.clone(),
            },
            tokio::spawn,
        ))
        .data(DataLoader::new(
            CitedSpeciesByReferenceIdLoader {
                graph: graph.clone(),
            },
            tokio::spawn,
        ))
}
