//! GraphQL surface for `bms-core` (async-graphql, code-first). GraphQL-first
//! per DES-001. The `app` crate merges these fragments into the root schema.

pub mod loaders;
pub mod media;
pub mod people;
pub mod reference;
pub mod species;
pub mod user;

/// The `Media` interface + `ImageMedia` concrete type + the `media(id)` browse
/// query (DES-008); re-exported for `CoreQuery` and the app's media surfaces.
pub use media::{ImageMedia, Media, MediaQuery};
/// The `Agent` interface (Person | Group); re-exported so subdiscipline crates
/// can type their own agent edges (`Specimen.preparedBy`, `…collectedBy`).
pub use people::Agent;
pub use people::{PeopleMutation, PeopleQuery};
pub use reference::ReferenceQuery;
pub use species::SpeciesQuery;
pub use user::{UserMutation, UserQuery};

/// Reusable string-match filter input (DES-004 §4); defined with the species
/// surface, re-exported here so every entity filter (and subdiscipline crates)
/// can share one `StringFilter` GraphQL type.
pub use species::StringFilter;
