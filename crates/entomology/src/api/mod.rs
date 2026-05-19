//! API layer (entomology) — its own GraphQL + REST surface, merged with the
//! other contexts at the `app` axum front door (DES-001).
//!
//! Empty in Phase A; implemented in Phase C.

pub mod graphql;
pub mod rest;
