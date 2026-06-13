//! Operational `:User` domain types (DES-007 §Authorization).
//!
//! `:User` is operational data, not catalogue data — it backs the auth layer
//! and has no edges to taxa/specimens/etc. (DES-002.002).
//!
//! Pragmatic exception to the "domain is framework-free" rule (DES-001 is a
//! *pragmatic* layered monolith, not strict clean architecture): [`Role`] and
//! [`UserStatus`] derive `async_graphql::Enum` here so a single enum serves the
//! repository, the guards, and the GraphQL surface without mirror-type
//! boilerplate. They remain plain, I/O-free value objects.

use async_graphql::Enum;
use chrono::{DateTime, Utc};

/// Authorization role. **Hierarchical and totally ordered**: `ADMIN > EDITOR >
/// VIEWER` (DES-007 §Role model). Declaration order is ascending so the derived
/// `Ord` gives `Viewer < Editor < Admin` — an endpoint requiring `EDITOR`
/// accepts `EDITOR` and `ADMIN` via `>=`.
#[derive(Enum, Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Debug, Hash)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum Role {
    Viewer,
    Editor,
    Admin,
}

impl Role {
    /// Parse the stored Neo4j string (`'ADMIN'`/`'EDITOR'`/`'VIEWER'`).
    pub fn from_stored(s: &str) -> Option<Self> {
        match s {
            "VIEWER" => Some(Role::Viewer),
            "EDITOR" => Some(Role::Editor),
            "ADMIN" => Some(Role::Admin),
            _ => None,
        }
    }

    /// The canonical stored string.
    pub fn as_stored(self) -> &'static str {
        match self {
            Role::Viewer => "VIEWER",
            Role::Editor => "EDITOR",
            Role::Admin => "ADMIN",
        }
    }
}

/// Account status. `DISABLED` users authenticate but are refused at the gate.
#[derive(Enum, Copy, Clone, Eq, PartialEq, Debug)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum UserStatus {
    Active,
    Disabled,
}

impl UserStatus {
    pub fn from_stored(s: &str) -> Option<Self> {
        match s {
            "ACTIVE" => Some(UserStatus::Active),
            "DISABLED" => Some(UserStatus::Disabled),
            _ => None,
        }
    }

    pub fn as_stored(self) -> &'static str {
        match self {
            UserStatus::Active => "ACTIVE",
            UserStatus::Disabled => "DISABLED",
        }
    }
}

/// A `:User` row as loaded from Neo4j. The GraphQL `User` object wraps this and
/// applies the admin-only visibility rule on `subject` (DES-007).
#[derive(Clone, Debug)]
pub struct User {
    pub user_id: String,
    pub provider_id: String,
    pub subject: String,
    pub email: String,
    pub display_name: String,
    pub role: Role,
    pub status: UserStatus,
    pub created_at: DateTime<Utc>,
    pub last_seen_at: Option<DateTime<Utc>>,
}
