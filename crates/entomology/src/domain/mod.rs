//! Domain layer (entomology) — specimen/collection/locality entities and their
//! trait abstractions. Pure: no I/O. May depend on `bms_core` domain types;
//! never the reverse.

pub mod collection_event;
pub mod locality;
pub mod specimen;
