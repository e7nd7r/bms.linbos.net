//! # bms-core
//!
//! The **generic bounded context** of the Biodiversity Management System:
//! taxonomy & nomenclature, people/agents, projects & multi-site scoping,
//! media, references, localities & distribution (see DES-002).
//!
//! Layered modules (pragmatic layered modular monolith — DES-001, *not* strict
//! clean architecture, no separate `ports` layer; trait abstractions live in
//! [`domain`]):
//!
//! - [`domain`] — entities, value objects, repository/infra trait abstractions
//! - [`repositories`] — persistence orchestration over `infra`
//! - [`infra`] — `DatabaseAdapter` (Neo4j) + `CloudProvider` (S3/MinIO)
//! - [`actions`] — use-case / application services
//! - [`api`] — this context's GraphQL + REST surface
//! - [`auth`] — multi-provider authentication (DES-007)

pub mod actions;
pub mod api;
pub mod auth;
pub mod domain;
pub mod infra;
pub mod repositories;
