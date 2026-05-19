//! Infrastructure adapters. Per DES-001 this owns:
//!
//! - `DatabaseAdapter` — the Neo4j (Bolt) driver wrapper
//! - `CloudProvider` — S3-compatible object storage (MinIO in local dev)
//!
//! `repositories` consume these; nothing here leaks into `domain`. Wiring is
//! done at the `app` front door via axum DI.
//!
//! Empty in Phase A (no driver dependencies pulled in yet).
