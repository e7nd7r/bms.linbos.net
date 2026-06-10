//! GraphQL surface for `bms-core` (async-graphql, code-first). GraphQL-first
//! per DES-001. The `app` crate merges these fragments into the root schema.

pub mod user;

pub use user::{UserMutation, UserQuery};
