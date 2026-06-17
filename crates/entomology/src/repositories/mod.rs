//! Repositories (entomology) — persistence orchestration over the shared Neo4j
//! pool for specimens, collection events, and localities. Reads cross-boundary
//! edges (a specimen's species, via the current determination) by projecting
//! `bms-core` types — the one-way `entomology → core` dependency.

pub mod collection_event;
pub mod locality;
pub mod specimen;
