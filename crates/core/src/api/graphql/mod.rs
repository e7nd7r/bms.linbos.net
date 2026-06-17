//! GraphQL surface for `bms-core` (async-graphql, code-first). GraphQL-first
//! per DES-001. The `app` crate merges these fragments into the root schema.

pub mod loaders;
pub mod species;
pub mod user;

pub use species::SpeciesQuery;
pub use user::{UserMutation, UserQuery};
