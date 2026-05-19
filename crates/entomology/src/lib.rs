//! # bms-entomology
//!
//! The **entomology extension** bounded context: collections / collecting
//! events, specimens, determinations (see DES-002). Extends [`bms_core`] with
//! a strict **one-way dependency** (`entomology -> core`, never the reverse).
//!
//! Same layered module layout as `bms-core` ([`domain`], [`repositories`],
//! [`infra`], [`actions`], [`api`]).
//!
//! Phase A scaffold: structure only, **no domain logic yet**.

/// Re-export of the generic context. Makes the one-way dependency explicit and
/// lets entomology code refer to shared core types via `crate::core_ctx`.
pub use bms_core as core_ctx;

pub mod actions;
pub mod api;
pub mod domain;
pub mod infra;
pub mod repositories;
