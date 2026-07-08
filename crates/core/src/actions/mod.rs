//! Actions — application/use-case services that compose `repositories` +
//! `infra` and enforce cross-entity invariants. The API layer calls into here.
//!
//! [`media`] is the first: image upload + on-demand renditions (DES-008).

pub mod media;
