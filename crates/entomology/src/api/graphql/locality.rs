//! `Locality` GraphQL object (entomology). Leaf entity — scalar fields only.

use async_graphql::{SimpleObject, ID};

use super::support::encode_id;
use crate::domain::locality::Locality;

pub const LOCALITY_PREFIX: &str = "locality_";

#[derive(SimpleObject)]
#[graphql(name = "Locality")]
pub struct LocalityObject {
    pub id: ID,
    pub locality_code: String,
    pub name: Option<String>,
    pub country: Option<String>,
    pub state_province: Option<String>,
    pub district: Option<String>,
    /// Stored as strings in the migrated graph (typed Float deferred).
    pub latitude: Option<String>,
    pub longitude: Option<String>,
    pub elevation: Option<String>,
}

impl From<Locality> for LocalityObject {
    fn from(l: Locality) -> Self {
        Self {
            id: encode_id(LOCALITY_PREFIX, &l.locality_id),
            locality_code: l.locality_code,
            name: l.name,
            country: l.country,
            state_province: l.state_province,
            district: l.district,
            latitude: l.latitude,
            longitude: l.longitude,
            elevation: l.elevation,
        }
    }
}
