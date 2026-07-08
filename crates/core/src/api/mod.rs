//! API layer — this bounded context's own GraphQL + REST surface. The `app`
//! crate merges each context's surface at a single axum front door (DES-001).
//!
//! EPIC002-F2-01 lands the first real surface: the `:User` management schema +
//! authorization primitives (DES-007).

pub mod audit;
pub mod auth;
pub mod graphql;
pub mod rest;

use async_graphql::MergedObject;

use graphql::{
    MediaQuery, PeopleMutation, PeopleQuery, ReferenceQuery, SpeciesQuery, UserMutation, UserQuery,
};

/// Attach `bms-core`'s request-scoped DataLoaders to a GraphQL request
/// (DES-004 §8). The app's GraphQL handler calls this once per request.
pub use graphql::loaders::attach as attach_loaders;

/// `bms-core`'s root-`Query` contribution (DES-004 §2 composition). `app` merges
/// this into the schema's top-level `Query`. More fragments join here in F3.
#[derive(MergedObject, Default)]
pub struct CoreQuery(
    UserQuery,
    SpeciesQuery,
    PeopleQuery,
    ReferenceQuery,
    MediaQuery,
);

/// `bms-core`'s root-`Mutation` contribution.
#[derive(MergedObject, Default)]
pub struct CoreMutation(UserMutation, PeopleMutation);
