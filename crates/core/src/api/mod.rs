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

use graphql::{UserMutation, UserQuery};

/// `bms-core`'s root-`Query` contribution (DES-004 §2 composition). `app` merges
/// this into the schema's top-level `Query`. More fragments join here in F3.
#[derive(MergedObject, Default)]
pub struct CoreQuery(UserQuery);

/// `bms-core`'s root-`Mutation` contribution.
#[derive(MergedObject, Default)]
pub struct CoreMutation(UserMutation);
