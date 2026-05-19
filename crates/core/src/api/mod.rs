//! API layer — this bounded context's own GraphQL + REST surface. The `app`
//! crate merges each context's surface at a single axum front door (DES-001).
//!
//! Empty in Phase A; implemented in Phase C.

pub mod graphql;
pub mod rest;
