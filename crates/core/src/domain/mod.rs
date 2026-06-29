//! Domain layer — entities, value objects, and the repository/infra **trait
//! abstractions** (these live here by decision; there is no separate `ports`
//! layer — DES-001). Pure: no I/O. (Pragmatic exception: [`user`] value-object
//! enums derive `async_graphql::Enum` — see the module note.)

pub mod determination;
pub mod media;
pub mod people;
pub mod reference;
pub mod taxon;
pub mod user;
