//! GraphQL schema for `bms serve` (async-graphql, code-first).
//!
//! The root `Query`/`Mutation` are `MergedObject`s composed from the app-local
//! `capabilities` field plus each crate's fragments (DES-004 §2). F2-01 merges
//! `bms-core`'s `:User` management surface (`CoreQuery`/`CoreMutation`).
//!
//! `capabilities` is the one public field (DES-005/DES-007) — every other field
//! is role-guarded in its owning crate. The Neo4j pool is injected as schema
//! data; `bms-core` resolvers read it via `ctx.data::<Graph>()`.

use std::sync::Arc;

use async_graphql::{EmptySubscription, MergedObject, Object, Schema, SchemaBuilder, SimpleObject};
use bms_core::api::auth::Public;
use bms_core::api::{CoreMutation, CoreQuery};
use bms_core::infra::CloudProvider;
use bms_entomology::api::EntomologyQuery;
use chrono::{DateTime, Utc};
use neo4rs::Graph;

/// API contract version reported by `capabilities` (tracks DES-004).
const API_VERSION: &str = "1.0";

/// Root query: the public `capabilities` field + every crate's query fragment
/// (the one place that knows about both core and entomology — DES-004 §2).
#[derive(MergedObject, Default)]
pub struct Query(CapabilitiesQuery, CoreQuery, EntomologyQuery);

/// Root mutation: every crate's mutation fragment.
#[derive(MergedObject, Default)]
pub struct Mutation(CoreMutation);

/// The composed schema type.
pub type BmsSchema = Schema<Query, Mutation, EmptySubscription>;

/// Schema builder with the root objects wired but no data yet — callers inject
/// the Neo4j pool (and, later, loaders) before `.finish()`.
pub fn schema_builder() -> SchemaBuilder<Query, Mutation, EmptySubscription> {
    Schema::build(Query::default(), Mutation::default(), EmptySubscription)
}

/// Build the root schema with the Neo4j pool + media `CloudProvider` injected as
/// resolver data (the media `url`/`derived` resolvers read the provider).
pub fn build_schema(graph: Graph, cloud: Arc<CloudProvider>) -> BmsSchema {
    schema_builder().data(graph).data(cloud).finish()
}

/// App-local query fragment holding the public `capabilities` field.
#[derive(Default)]
pub struct CapabilitiesQuery;

#[Object]
impl CapabilitiesQuery {
    /// Server + discipline capabilities for the current deployment (DES-005).
    /// The one public, unauthenticated field — the UI calls it once at boot.
    #[graphql(guard = "Public")]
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
    use async_graphql::Request;
    use bms_core::api::auth::AuthContext;
    use bms_core::domain::user::Role;

    fn auth(role: Role) -> AuthContext {
        AuthContext {
            user_id: "01HMQ4F00000000000FANOGUE00".into(),
            provider_id: "local".into(),
            subject: "tester".into(),
            role,
        }
    }

    /// No Graph needed: `capabilities` is public and DB-free.
    #[tokio::test]
    async fn capabilities_is_public() {
        let schema = schema_builder().finish();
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
        assert!(caps["disciplines"].as_array().unwrap().is_empty());
        assert_eq!(caps["features"].as_array().unwrap().len(), 2);
    }

    /// Guards run before resolvers, so these need no Graph: an anonymous caller
    /// is rejected with UNAUTHORIZED, an under-privileged one with FORBIDDEN.
    #[tokio::test]
    async fn me_requires_authentication() {
        let schema = schema_builder().finish();
        let res = schema.execute("{ me { id } }").await;
        let ext = res.errors[0].extensions.as_ref().unwrap();
        assert_eq!(
            ext.get("code"),
            Some(&async_graphql::Value::from("UNAUTHORIZED"))
        );
    }

    /// The `Agent` interface is registered with `Person`/`Group` as members,
    /// and the entomology/core agent edges reference it. Introspection is
    /// DB-free (no resolver runs), so no Graph is needed.
    #[tokio::test]
    async fn agent_interface_and_edges_are_wired() {
        let schema = schema_builder().finish();

        let res = schema
            .execute(
                "{ __type(name: \"Agent\") { kind possibleTypes { name } } \
                   specimen: __type(name: \"Specimen\") { fields { name } } \
                   ce: __type(name: \"CollectionEvent\") { fields { name } } \
                   det: __type(name: \"Determination\") { fields { name } } }",
            )
            .await;
        assert!(res.errors.is_empty(), "errors: {:?}", res.errors);
        let data = res.data.into_json().unwrap();

        assert_eq!(data["__type"]["kind"], "INTERFACE");
        let members: Vec<&str> = data["__type"]["possibleTypes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert!(members.contains(&"Person") && members.contains(&"Group"));

        let field_names = |key: &str| -> Vec<String> {
            data[key]["fields"]
                .as_array()
                .unwrap()
                .iter()
                .map(|f| f["name"].as_str().unwrap().to_string())
                .collect()
        };
        assert!(field_names("specimen").iter().any(|f| f == "preparedBy"));
        assert!(field_names("specimen").iter().any(|f| f == "depositedAt"));
        assert!(field_names("ce").iter().any(|f| f == "collectedBy"));
        assert!(field_names("det").iter().any(|f| f == "determinedBy"));
    }

    /// The `Reference` type is registered with its `cites` nested edge, and the
    /// root `reference`/`referenceList` queries are merged in. DB-free.
    #[tokio::test]
    async fn reference_surface_is_wired() {
        let schema = schema_builder().finish();
        let res = schema
            .execute(
                "{ ref: __type(name: \"Reference\") { fields { name } } \
                   root: __type(name: \"Query\") { fields { name } } }",
            )
            .await;
        assert!(res.errors.is_empty(), "errors: {:?}", res.errors);
        let data = res.data.into_json().unwrap();

        let ref_fields: Vec<&str> = data["ref"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["name"].as_str().unwrap())
            .collect();
        assert!(ref_fields.contains(&"title") && ref_fields.contains(&"cites"));

        let root_fields: Vec<&str> = data["root"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["name"].as_str().unwrap())
            .collect();
        assert!(root_fields.contains(&"reference") && root_fields.contains(&"referenceList"));
    }

    #[tokio::test]
    async fn users_requires_admin() {
        let schema = schema_builder().finish();
        // VIEWER is authenticated but under-privileged for an ADMIN field.
        let res = schema
            .execute(Request::new("{ users { edges { node { id } } } }").data(auth(Role::Viewer)))
            .await;
        let ext = res.errors[0].extensions.as_ref().unwrap();
        assert_eq!(
            ext.get("code"),
            Some(&async_graphql::Value::from("FORBIDDEN"))
        );
    }

    /// The `mergeOrganizations` mutation + its result type are wired into the
    /// root `Mutation`. DB-free introspection.
    #[tokio::test]
    async fn merge_organizations_is_wired() {
        let schema = schema_builder().finish();
        let res = schema
            .execute(
                "{ mut: __type(name: \"Mutation\") { fields { name } } \
                   result: __type(name: \"MergeOrganizationsResult\") { fields { name } } }",
            )
            .await;
        assert!(res.errors.is_empty(), "errors: {:?}", res.errors);
        let data = res.data.into_json().unwrap();

        let mut_fields: Vec<&str> = data["mut"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["name"].as_str().unwrap())
            .collect();
        assert!(mut_fields.contains(&"mergeOrganizations"));

        let result_fields: Vec<&str> = data["result"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["name"].as_str().unwrap())
            .collect();
        assert!(result_fields.contains(&"organization"));
        assert!(result_fields.contains(&"repointedEdges"));
    }

    /// The polymorphic media surface is wired: `Media` is an INTERFACE with
    /// `ImageMedia` as a possible type, `ImageMedia` exposes the image-specific
    /// fields, and the root `media(id)` query is merged in. DB-free.
    #[tokio::test]
    async fn media_surface_is_wired() {
        let schema = schema_builder().finish();
        let res = schema
            .execute(
                "{ media: __type(name: \"Media\") { kind possibleTypes { name } } \
                   img: __type(name: \"ImageMedia\") { interfaces { name } fields { name } } \
                   root: __type(name: \"Query\") { fields { name } } }",
            )
            .await;
        assert!(res.errors.is_empty(), "errors: {:?}", res.errors);
        let data = res.data.into_json().unwrap();

        assert_eq!(data["media"]["kind"], "INTERFACE");
        let possible: Vec<&str> = data["media"]["possibleTypes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert!(possible.contains(&"ImageMedia"));

        let img_ifaces: Vec<&str> = data["img"]["interfaces"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert!(img_ifaces.contains(&"Media"));
        let img_fields: Vec<&str> = data["img"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["name"].as_str().unwrap())
            .collect();
        for f in ["url", "derived", "width", "height", "mediaType"] {
            assert!(img_fields.contains(&f), "ImageMedia missing {f}");
        }

        let root_fields: Vec<&str> = data["root"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["name"].as_str().unwrap())
            .collect();
        assert!(root_fields.contains(&"media"));
    }

    /// The merge is EDITOR-gated: guards run before the resolver, so a VIEWER is
    /// refused with FORBIDDEN without touching the DB.
    #[tokio::test]
    async fn merge_organizations_requires_editor() {
        let schema = schema_builder().finish();
        let res = schema
            .execute(
                Request::new(
                    "mutation { mergeOrganizations(input: { \
                       survivorId: \"organization_a\", duplicateId: \"organization_b\" }) \
                       { repointedEdges } }",
                )
                .data(auth(Role::Viewer)),
            )
            .await;
        let ext = res.errors[0].extensions.as_ref().unwrap();
        assert_eq!(
            ext.get("code"),
            Some(&async_graphql::Value::from("FORBIDDEN"))
        );
    }
}
