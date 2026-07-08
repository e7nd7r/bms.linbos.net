//! Repositories — concrete persistence orchestration that implements the
//! `domain` trait abstractions by consuming [`crate::infra`]. Maps between
//! graph rows and domain types.

pub mod idempotency;
pub mod media;
pub mod people;
pub mod reference;
pub mod taxon;
pub mod user;
