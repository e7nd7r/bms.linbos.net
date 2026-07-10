//! Infrastructure adapters. Per DES-001 this owns:
//!
//! - `DatabaseAdapter` — the Neo4j (Bolt) driver wrapper (the shared `neo4rs`
//!   pool is threaded directly for now; a dedicated wrapper lands if needed)
//! - [`CloudProvider`] — S3-compatible object storage (MinIO in local dev)
//!
//! `repositories` and the media serving path consume these; nothing here leaks
//! into `domain`. Wiring is done at the `app` front door via axum DI.

pub mod cloud;

pub use cloud::{CloudProvider, MediaStorageConfig};
