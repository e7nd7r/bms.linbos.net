//! The WorkOS federation provider (DES-007 §WorkOS provider).
//!
//! WorkOS aggregates SSO connections (Google Workspace, Okta, Azure AD, …) and
//! presents as an OIDC-shaped issuer. From BMS's side it is just another
//! `IdentityProvider`: `verify_bearer` validates a WorkOS-signed RS256 access
//! token against the issuer's JWKS, selected by the token header's `kid`. There
//! is no `verify_password` — WorkOS callers obtain their token from the IdP
//! redirect flow and pass it on the `Authorization` header.
//!
//! A verified subject with no `:User` is rejected (`USER_NOT_PROVISIONED`) —
//! BMS does not auto-provision; admins invite users explicitly (createUser).

use async_trait::async_trait;
use jsonwebtoken::{decode, decode_header, Algorithm, DecodingKey, Validation};
use serde::Deserialize;

use super::jwks::JwksCache;
use super::provider::{AuthError, AuthenticatedSubject, IdentityProvider};

const PROVIDER_ID: &str = "workos";

/// Claims read off a WorkOS access token. `iss`/`aud`/`exp`/`nbf` are validated
/// by [`jsonwebtoken`] via [`Validation`]; the profile fields are optional hints
/// used only for auto-provisioning (never authoritative once the `:User` exists).
#[derive(Debug, Deserialize)]
struct WorkOsClaims {
    sub: String,
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    first_name: Option<String>,
    #[serde(default)]
    last_name: Option<String>,
}

/// Settings for a [`WorkOsProvider`]. Built from `BMS_AUTH_WORKOS_*` by the app.
pub struct WorkOsSettings {
    /// `iss` claim WorkOS stamps (also the registry routing key).
    pub issuer: String,
    /// Expected `aud` — the WorkOS client id.
    pub client_id: String,
    /// JWKS endpoint for signature verification.
    pub jwks_url: String,
    /// JWKS cache lifetime.
    pub jwks_cache_ttl: std::time::Duration,
}

pub struct WorkOsProvider {
    issuer: String,
    audience: String,
    jwks: JwksCache,
}

impl WorkOsProvider {
    pub fn new(settings: WorkOsSettings) -> Self {
        Self {
            jwks: JwksCache::new(settings.jwks_url, settings.jwks_cache_ttl),
            issuer: settings.issuer,
            audience: settings.client_id,
        }
    }
}

#[async_trait]
impl IdentityProvider for WorkOsProvider {
    fn id(&self) -> &str {
        PROVIDER_ID
    }

    fn issuers(&self) -> Vec<String> {
        vec![self.issuer.clone()]
    }

    async fn verify_bearer(&self, token: &str) -> Result<AuthenticatedSubject, AuthError> {
        // Read the `kid` from the (unverified) header to pick the signing key;
        // the signature is checked by `decode` below against that very key.
        let header = decode_header(token).map_err(|e| AuthError::MalformedToken(e.to_string()))?;
        let kid = header
            .kid
            .ok_or_else(|| AuthError::MalformedToken("token header missing kid".into()))?;
        let key = self.jwks.decoding_key(&kid).await?;
        let claims = verify_claims(token, &key, &self.issuer, &self.audience)?;
        Ok(AuthenticatedSubject {
            subject: claims.sub,
            email_hint: claims.email,
            display_name_hint: display_name(&claims.first_name, &claims.last_name),
        })
    }
}

/// Verify an RS256 token's signature + `iss`/`aud`/`exp`/`nbf` against `key`.
/// Pure (no I/O) so it is unit-tested directly with an in-memory key.
fn verify_claims(
    token: &str,
    key: &DecodingKey,
    issuer: &str,
    audience: &str,
) -> Result<WorkOsClaims, AuthError> {
    let mut validation = Validation::new(Algorithm::RS256);
    validation.set_issuer(&[issuer]);
    validation.set_audience(&[audience]);
    validation.validate_nbf = true;
    decode::<WorkOsClaims>(token, key, &validation)
        .map(|data| data.claims)
        .map_err(|e| match e.kind() {
            jsonwebtoken::errors::ErrorKind::ExpiredSignature => AuthError::TokenExpired,
            _ => AuthError::MalformedToken(e.to_string()),
        })
}

/// Best-effort display name from the WorkOS first/last hints; `None` if neither
/// is present (the authenticator falls back to the subject).
fn display_name(first: &Option<String>, last: &Option<String>) -> Option<String> {
    let joined = [first.as_deref(), last.as_deref()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ");
    let trimmed = joined.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::jwks::parse_jwks;
    use jsonwebtoken::{encode, EncodingKey, Header};
    use rsa::pkcs1::{EncodeRsaPrivateKey, LineEnding};
    use rsa::{RsaPrivateKey, RsaPublicKey};
    use serde::Serialize;
    use std::time::{SystemTime, UNIX_EPOCH};

    const KID: &str = "test-kid";
    const ISSUER: &str = "https://api.workos.com/user_management/conn_test";
    const AUDIENCE: &str = "client_test";

    #[derive(Serialize)]
    struct TestClaims {
        iss: String,
        sub: String,
        aud: String,
        exp: i64,
        nbf: i64,
        email: String,
        first_name: String,
        last_name: String,
    }

    fn now() -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64
    }

    /// Sign a token with `private` under `KID`, returning (token, jwks-json).
    fn signed(private: &RsaPrivateKey, claims: &TestClaims) -> (String, serde_json::Value) {
        let pem = private.to_pkcs1_pem(LineEnding::LF).unwrap();
        let enc = EncodingKey::from_rsa_pem(pem.as_bytes()).unwrap();
        let mut header = Header::new(Algorithm::RS256);
        header.kid = Some(KID.to_string());
        let token = encode(&header, claims, &enc).unwrap();
        let jwks = crate::auth::jwks::jwks_json(&RsaPublicKey::from(private), KID);
        (token, jwks)
    }

    fn valid_claims() -> TestClaims {
        TestClaims {
            iss: ISSUER.to_string(),
            sub: "user_01ABC".to_string(),
            aud: AUDIENCE.to_string(),
            exp: now() + 3600,
            nbf: now() - 10,
            email: "scientist@unam.mx".to_string(),
            first_name: "Ada".to_string(),
            last_name: "Lovelace".to_string(),
        }
    }

    fn key_for(jwks: &serde_json::Value) -> DecodingKey {
        parse_jwks(jwks).unwrap().remove(KID).unwrap()
    }

    #[test]
    fn verifies_a_valid_token_via_mock_jwks() {
        let private = RsaPrivateKey::new(&mut rand::rngs::OsRng, 2048).unwrap();
        let (token, jwks) = signed(&private, &valid_claims());

        let claims = verify_claims(&token, &key_for(&jwks), ISSUER, AUDIENCE).unwrap();
        assert_eq!(claims.sub, "user_01ABC");
        assert_eq!(claims.email.as_deref(), Some("scientist@unam.mx"));
        assert_eq!(
            display_name(&claims.first_name, &claims.last_name).as_deref(),
            Some("Ada Lovelace")
        );
    }

    #[test]
    fn rejects_wrong_issuer_and_audience() {
        let private = RsaPrivateKey::new(&mut rand::rngs::OsRng, 2048).unwrap();
        let (token, jwks) = signed(&private, &valid_claims());
        let key = key_for(&jwks);

        assert!(verify_claims(&token, &key, "https://evil.example", AUDIENCE).is_err());
        assert!(verify_claims(&token, &key, ISSUER, "wrong-client").is_err());
    }

    #[test]
    fn rejects_expired_token() {
        let private = RsaPrivateKey::new(&mut rand::rngs::OsRng, 2048).unwrap();
        let mut claims = valid_claims();
        claims.exp = now() - 3600; // well past jsonwebtoken's default 60s leeway
        let (token, jwks) = signed(&private, &claims);

        let err = verify_claims(&token, &key_for(&jwks), ISSUER, AUDIENCE).unwrap_err();
        assert!(matches!(err, AuthError::TokenExpired));
    }

    #[test]
    fn rejects_token_signed_by_a_different_key() {
        // Token signed by key A, but verified against key B's JWKS → signature fails.
        let signer = RsaPrivateKey::new(&mut rand::rngs::OsRng, 2048).unwrap();
        let (token, _) = signed(&signer, &valid_claims());

        let other = RsaPrivateKey::new(&mut rand::rngs::OsRng, 2048).unwrap();
        let other_jwks = crate::auth::jwks::jwks_json(&RsaPublicKey::from(&other), KID);

        assert!(verify_claims(&token, &key_for(&other_jwks), ISSUER, AUDIENCE).is_err());
    }
}
