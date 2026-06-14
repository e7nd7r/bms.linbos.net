//! The bearer-token [`Authenticator`] backed by the provider registry
//! (DES-007 §Request lifecycle). Turns a bearer token into an [`AuthContext`]:
//! route by `iss` → provider verifies → `:User` lookup → role + status gate.

use std::sync::Arc;

use async_trait::async_trait;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use neo4rs::Graph;

use super::registry::ProviderRegistry;
use crate::api::auth::{codes, AuthContext, AuthOutcome, Authenticator};
use crate::domain::user::UserStatus;
use crate::repositories::user::UserRepo;

pub struct ProviderAuthenticator {
    registry: Arc<ProviderRegistry>,
    graph: Graph,
}

impl ProviderAuthenticator {
    pub fn new(registry: Arc<ProviderRegistry>, graph: Graph) -> Self {
        Self { registry, graph }
    }
}

#[async_trait]
impl Authenticator for ProviderAuthenticator {
    async fn authenticate(&self, bearer: Option<&str>) -> AuthOutcome {
        let Some(token) = bearer else {
            return AuthOutcome::Anonymous;
        };
        // Read `iss` WITHOUT verifying, only to pick the provider; the signature
        // is checked by `verify_bearer` below (standard decode-vs-verify split).
        let Some(issuer) = read_issuer_unverified(token) else {
            return AuthOutcome::Anonymous;
        };
        let Some(provider) = self.registry.by_issuer(&issuer) else {
            return AuthOutcome::Anonymous; // unknown issuer ⇒ treat as anonymous
        };
        let subject = match provider.verify_bearer(token).await {
            Ok(s) => s,
            Err(e) => {
                tracing::debug!(error = %e, "bearer verification failed");
                return AuthOutcome::Anonymous;
            }
        };

        let repo = UserRepo::new(&self.graph);
        match repo
            .find_by_provider_subject(provider.id(), &subject.subject)
            .await
        {
            Ok(Some(user)) => {
                if user.status == UserStatus::Disabled {
                    return AuthOutcome::Rejected(codes::USER_DISABLED);
                }
                // Best-effort last-seen stamp; never fail auth over it.
                if let Err(e) = repo.touch_last_seen(&user.user_id).await {
                    tracing::warn!(error = ?e, "failed to stamp lastSeenAt");
                }
                AuthOutcome::Authenticated(AuthContext {
                    user_id: user.user_id,
                    provider_id: user.provider_id,
                    subject: user.subject,
                    role: user.role,
                })
            }
            Ok(None) => AuthOutcome::Rejected(codes::USER_NOT_PROVISIONED),
            Err(e) => {
                tracing::error!(error = ?e, "user lookup failed during authentication");
                AuthOutcome::Anonymous
            }
        }
    }
}

/// Extract the `iss` claim from a JWT payload without verifying the signature.
fn read_issuer_unverified(token: &str) -> Option<String> {
    let payload = token.split('.').nth(1)?;
    let bytes = URL_SAFE_NO_PAD.decode(payload).ok()?;
    let json: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    json.get("iss")?.as_str().map(str::to_owned)
}
