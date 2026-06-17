//! `Specimen` GraphQL object (entomology) + its filter. The boundary-crossing
//! `species` edge (a core `Species`, via the current determination) and the
//! `collectionEvent` edge are loader-backed forward resolvers — defined here on
//! the entomology-owned `Specimen` type, which may freely name `bms-core` types
//! (the one-way `entomology → core` dependency). This is the replacement for the
//! unbuildable `Species.entomology` namespace (DES-004 §2, amended F3-02).

use async_graphql::dataloader::DataLoader;
use async_graphql::{ComplexObject, Context, InputObject, Result, SimpleObject, ID};

use bms_core::api::graphql::species::{SpeciesObject, StringFilter};

use super::collection_event::CollectionEventObject;
use super::loaders::{CollectionEventBySpecimenIdLoader, SpeciesBySpecimenIdLoader};
use super::support::{decode_id, encode_id};
use crate::domain::specimen::Specimen;
use crate::repositories::specimen::SpecimenQuery as SpecimenRepoQuery;

pub const SPECIMEN_PREFIX: &str = "specimen_";
/// Prefix of a `Species` global id, for decoding the `inTaxon` filter. Kept
/// local (core does not export it); must match `bms-core`'s `species_`.
const SPECIES_PREFIX: &str = "species_";

#[derive(SimpleObject)]
#[graphql(complex, name = "Specimen")]
pub struct SpecimenObject {
    pub id: ID,
    pub specimen_code: String,
    pub type_status: Option<String>,
    pub stage_sex: Option<String>,
    pub storage: Option<String>,
    pub abundance: Option<String>,
    pub medium: Option<String>,
    pub date_prepared: Option<String>,
    #[graphql(skip)]
    specimen_id: String,
}

impl From<Specimen> for SpecimenObject {
    fn from(s: Specimen) -> Self {
        Self {
            id: encode_id(SPECIMEN_PREFIX, &s.specimen_id),
            specimen_code: s.specimen_code,
            type_status: s.type_status,
            stage_sex: s.stage_sex,
            storage: s.storage,
            abundance: s.abundance,
            medium: s.medium,
            date_prepared: s.date_prepared,
            specimen_id: s.specimen_id,
        }
    }
}

#[ComplexObject]
impl SpecimenObject {
    /// The determined taxon (core `Species`), via the **current** determination.
    /// The determined taxon may be a higher rank than species; the projection
    /// handles any rank.
    async fn species(&self, ctx: &Context<'_>) -> Result<Option<SpeciesObject>> {
        let loader = ctx.data_unchecked::<DataLoader<SpeciesBySpecimenIdLoader>>();
        Ok(loader
            .load_one(self.specimen_id.clone())
            .await
            .map_err(super::loader_err)?
            .map(SpeciesObject::from))
    }

    /// The collecting event this specimen came from (`FROM_COLLECTION`).
    async fn collection_event(&self, ctx: &Context<'_>) -> Result<Option<CollectionEventObject>> {
        let loader = ctx.data_unchecked::<DataLoader<CollectionEventBySpecimenIdLoader>>();
        Ok(loader
            .load_one(self.specimen_id.clone())
            .await
            .map_err(super::loader_err)?
            .map(CollectionEventObject::from))
    }
}

/// Specimen list filter (F3-02 subset). `inTaxon` is the first-class
/// reverse-access path replacing `species { entomology { specimens } }`.
#[derive(InputObject, Default)]
pub struct SpecimenFilter {
    pub code: Option<StringFilter>,
    pub type_status: Option<StringFilter>,
    /// A `Species` global id (`species_<ulid>`) — specimens whose current
    /// determination is that taxon.
    pub in_taxon: Option<ID>,
}

impl SpecimenFilter {
    pub fn to_repo(&self) -> Result<SpecimenRepoQuery> {
        let in_taxon = match &self.in_taxon {
            Some(id) => Some(decode_id(id, SPECIES_PREFIX)?),
            None => None,
        };
        Ok(SpecimenRepoQuery {
            code_eq: self.code.as_ref().and_then(|f| f.eq.clone()),
            type_status_contains: self.type_status.as_ref().and_then(|f| f.contains.clone()),
            in_taxon,
        })
    }
}
