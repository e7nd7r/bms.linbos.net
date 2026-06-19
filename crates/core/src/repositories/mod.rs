//! Repositories — concrete persistence orchestration that implements the
//! `domain` trait abstractions by consuming [`crate::infra`]. Maps between
//! graph rows and domain types.

pub mod people;
pub mod taxon;
pub mod user;
