//! GraphQL schema for `bms serve` (async-graphql, code-first).
//!
//! **F1 scaffold: `Query.capabilities` is the only field** — no domain schema
//! yet (DES-004 F1-01). `capabilities` is the UI's discovery contract
//! (DES-005): it reports server/api versions and which disciplines are live.
//! The discipline list is populated by the module registry in a later DES-005
//! slice; here it is always empty, which is a valid "core-only" response.

use async_graphql::{EmptyMutation, EmptySubscription, Object, Schema, SimpleObject};
use chrono::{DateTime, Utc};

/// API contract version reported by `capabilities` (tracks DES-004).
const API_VERSION: &str = "1.0";

/// The composed schema type. Mutations/subscriptions land in later slices.
pub type BmsSchema = Schema<Query, EmptyMutation, EmptySubscription>;

/// Build the root schema. Today: capabilities only.
pub fn build_schema() -> BmsSchema {
    Schema::build(Query, EmptyMutation, EmptySubscription).finish()
}

/// Root query. F1: `capabilities` only.
pub struct Query;

#[Object]
impl Query {
    /// Server + discipline capabilities for the current deployment (DES-005).
    /// Public and unauthenticated — the UI calls it once at boot.
    async fn capabilities(&self) -> ServerCapabilities {
        ServerCapabilities {
            server_version: env!("CARGO_PKG_VERSION").to_string(),
            api_version: API_VERSION.to_string(),
            // Populated by the module registry (later DES-005 slice). Empty =
            // valid core-only deployment.
            disciplines: Vec::new(),
            features: vec![
                FeatureFlag {
                    id: "graphql.subscriptions".to_string(),
                    enabled: false,
                },
                FeatureFlag {
                    id: "media.renditions.on_demand".to_string(),
                    enabled: false,
                },
            ],
            generated_at: Utc::now(),
        }
    }
}

/// Top-level capabilities response (DES-005 "Capabilities" contract).
#[derive(SimpleObject)]
pub struct ServerCapabilities {
    pub server_version: String,
    /// Tracks the DES-004 API contract version.
    pub api_version: String,
    pub disciplines: Vec<DisciplineCapability>,
    /// Global feature flags, not discipline-bound.
    pub features: Vec<FeatureFlag>,
    pub generated_at: DateTime<Utc>,
}

/// One discipline module's live status + metadata (DES-005).
#[derive(SimpleObject)]
pub struct DisciplineCapability {
    pub id: String,
    pub display_name: String,
    pub description: Option<String>,
    pub compiled_in: bool,
    pub enabled: bool,
    pub has_data: bool,
    pub root_queries: Vec<String>,
    pub root_mutations: Vec<String>,
    pub core_extensions: Vec<CoreExtensionInfo>,
    pub ui_hints: Option<DisciplineUiHints>,
}

/// Which core type a discipline extends, and via which field (DES-005).
#[derive(SimpleObject)]
pub struct CoreExtensionInfo {
    pub core_type: String,
    pub extension_field: String,
    pub extension_type: String,
}

/// UI rendering hints for a discipline (nullable; the UI may ignore them).
#[derive(SimpleObject)]
pub struct DisciplineUiHints {
    pub icon: Option<String>,
    pub primary_color: Option<String>,
    pub nav_order: Option<i32>,
}

/// A global, non-discipline feature toggle.
#[derive(SimpleObject)]
pub struct FeatureFlag {
    pub id: String,
    pub enabled: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn capabilities_resolves() {
        let schema = build_schema();
        let res = schema
            .execute(
                "{ capabilities { serverVersion apiVersion disciplines { id } \
                 features { id enabled } } }",
            )
            .await;
        assert!(res.errors.is_empty(), "errors: {:?}", res.errors);

        let data = res.data.into_json().unwrap();
        let caps = &data["capabilities"];
        assert_eq!(caps["apiVersion"], API_VERSION);
        assert_eq!(caps["serverVersion"], env!("CARGO_PKG_VERSION"));
        // Core-only deployment: no disciplines until the module registry lands.
        assert!(caps["disciplines"].as_array().unwrap().is_empty());
        assert_eq!(caps["features"].as_array().unwrap().len(), 2);
    }
}
