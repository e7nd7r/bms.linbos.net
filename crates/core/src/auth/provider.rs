//! The `IdentityProvider` abstraction (DES-007 §Authentication).
//!
//! One trait, two verification methods: `verify_bearer` (every provider) and
//! `verify_password` (password-style providers only). A provider's job ends
//! when it produces a verified `(providerId, subject)` pair — it carries **no**
//! notion of role; role lookup happens in the authorization layer.

use async_trait::async_trait;
use chrono::{DateTime, Utc};

/// A verified identity from a provider. Profile hints are for auto-provisioning
/// convenience only — never authoritative once the `:User` exists.
#[derive(Debug, Clone)]
pub struct AuthenticatedSubject {
    /// Stable identifier within the provider (OIDC `sub`; local: the username).
    pub subject: String,
    pub email_hint: Option<String>,
    pub display_name_hint: Option<String>,
}

/// Why a verification attempt failed. Maps to the DES-007 error codes at the
/// transport edge (login endpoint / bearer middleware).
#[derive(thiserror::Error, Debug)]
pub enum AuthError {
    #[error("invalid credentials")]
    InvalidCredentials,
    #[error("token expired")]
    TokenExpired,
    #[error("malformed token: {0}")]
    MalformedToken(String),
    #[error("unknown issuer")]
    UnknownIssuer,
    #[error("provider does not support this operation")]
    NotSupported,
    #[error("account locked until {0}")]
    LockedOut(DateTime<Utc>),
    #[error("provider unavailable: {0}")]
    Unavailable(String),
}

/// An authentication provider. Implementors live under [`crate::auth`]; the app
/// composes them into a [`super::registry::ProviderRegistry`] at startup.
#[async_trait]
pub trait IdentityProvider: Send + Sync + 'static {
    /// Stable provider id — the first half of the `:User` composite key
    /// (`"local"`, `"workos"`, …).
    fn id(&self) -> &str;

    /// The JWT `iss` value(s) this provider's tokens carry. Used by the bearer
    /// middleware to route an incoming token to the right provider. Owned
    /// because federated issuers come from runtime config (read once at
    /// registration).
    fn issuers(&self) -> Vec<String>;

    /// Verify a bearer token issued by (or on behalf of) this provider —
    /// signature + claims — and return the normalised identity.
    async fn verify_bearer(&self, token: &str) -> Result<AuthenticatedSubject, AuthError>;

    /// Verify a username/password pair. Only password-style providers override
    /// this; the default is `NotSupported`.
    async fn verify_password(
        &self,
        _username: &str,
        _password: &str,
    ) -> Result<AuthenticatedSubject, AuthError> {
        Err(AuthError::NotSupported)
    }
}
