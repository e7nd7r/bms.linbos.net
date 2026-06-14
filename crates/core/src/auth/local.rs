//! The always-on local password provider (DES-007 §Local password provider).
//!
//! `verify_password` checks lockout → Argon2id; on failure it bumps the
//! counter and applies the exponential lockout. `verify_bearer` validates the
//! BMS-issued session JWT (RS256) via the shared [`SessionKeys`] — the same
//! path a federated provider uses, so the authenticator is provider-agnostic.

use std::sync::Arc;

use async_trait::async_trait;
use chrono::Utc;
use neo4rs::Graph;

use super::credential::LocalCredentialRepo;
use super::jwt::{SessionKeys, ISSUER};
use super::lockout::lockout_after;
use super::provider::{AuthError, AuthenticatedSubject, IdentityProvider};
use crate::domain::user::UserStatus;

const ISSUERS: &[&str] = &[ISSUER];

pub struct LocalProvider {
    graph: Graph,
    keys: Arc<SessionKeys>,
}

impl LocalProvider {
    pub fn new(graph: Graph, keys: Arc<SessionKeys>) -> Self {
        Self { graph, keys }
    }
}

#[async_trait]
impl IdentityProvider for LocalProvider {
    fn id(&self) -> &str {
        "local"
    }

    fn issuers(&self) -> &[&str] {
        ISSUERS
    }

    async fn verify_bearer(&self, token: &str) -> Result<AuthenticatedSubject, AuthError> {
        let claims = self.keys.verify(token)?;
        Ok(AuthenticatedSubject {
            subject: claims.sub,
            email_hint: None,
            display_name_hint: None,
        })
    }

    async fn verify_password(
        &self,
        username: &str,
        password: &str,
    ) -> Result<AuthenticatedSubject, AuthError> {
        let repo = LocalCredentialRepo::new(&self.graph);
        let login = repo
            .find(username)
            .await
            .map_err(|e| AuthError::Unavailable(e.to_string()))?
            .ok_or(AuthError::InvalidCredentials)?; // same error as bad password

        // Lockout takes precedence over the password check.
        if let Some(until) = login.locked_until {
            if until > Utc::now() {
                return Err(AuthError::LockedOut(until));
            }
        }
        // A disabled account never receives a token (don't reveal the reason).
        if login.status == UserStatus::Disabled {
            return Err(AuthError::InvalidCredentials);
        }

        let ok = super::password::verify(password, &login.password_hash)
            .map_err(|e| AuthError::Unavailable(e.to_string()))?;
        if ok {
            repo.reset_failures(&login.user_id)
                .await
                .map_err(|e| AuthError::Unavailable(e.to_string()))?;
            Ok(AuthenticatedSubject {
                subject: username.to_string(),
                email_hint: None,
                display_name_hint: None,
            })
        } else {
            let next = login.failed_attempts + 1;
            let until = lockout_after(next as u32)
                .and_then(|d| chrono::Duration::from_std(d).ok())
                .map(|d| Utc::now() + d);
            repo.record_failure(&login.user_id, next, until)
                .await
                .map_err(|e| AuthError::Unavailable(e.to_string()))?;
            Err(AuthError::InvalidCredentials)
        }
    }
}
