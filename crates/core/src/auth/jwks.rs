//! OIDC JWKS fetching + caching for federated providers (DES-007 §Token
//! verification). A federated provider verifies a bearer token's RS256
//! signature against the issuer's published JSON Web Key Set, selected by the
//! token header's `kid`.
//!
//! Two layers, split for testability:
//! - [`parse_jwks`] — pure JWKS-JSON → `kid`→[`DecodingKey`] map (unit-tested).
//! - [`JwksCache`] — the network + TTL cache around it (I/O, not unit-tested).

use std::collections::HashMap;
use std::sync::RwLock;
use std::time::{Duration, Instant};

use jsonwebtoken::DecodingKey;
use serde::Deserialize;

use super::provider::AuthError;

/// One JSON Web Key. Only RSA signing keys are supported (WorkOS, Auth0, and
/// most OIDC IdPs sign with RS256); other `kty`s are ignored at parse time.
#[derive(Debug, Clone, Deserialize)]
struct Jwk {
    kid: String,
    #[serde(default)]
    kty: String,
    /// RSA modulus, base64url (no padding).
    n: Option<String>,
    /// RSA exponent, base64url (no padding).
    e: Option<String>,
}

#[derive(Debug, Deserialize)]
struct JwksDoc {
    keys: Vec<Jwk>,
}

/// Parse a JWKS document into a `kid` → [`DecodingKey`] map. Non-RSA keys and
/// keys missing `n`/`e` are skipped (an IdP may publish encryption keys too).
pub fn parse_jwks(doc: &serde_json::Value) -> Result<HashMap<String, DecodingKey>, AuthError> {
    let parsed: JwksDoc = serde_json::from_value(doc.clone())
        .map_err(|e| AuthError::Unavailable(format!("malformed JWKS: {e}")))?;
    let mut keys = HashMap::new();
    for jwk in parsed.keys {
        if jwk.kty != "RSA" {
            continue;
        }
        let (Some(n), Some(e)) = (jwk.n.as_deref(), jwk.e.as_deref()) else {
            continue;
        };
        match DecodingKey::from_rsa_components(n, e) {
            Ok(key) => {
                keys.insert(jwk.kid, key);
            }
            Err(err) => {
                tracing::warn!(kid = %jwk.kid, error = %err, "skipping unparseable JWK");
            }
        }
    }
    Ok(keys)
}

struct Cached {
    keys: HashMap<String, DecodingKey>,
    fetched_at: Instant,
}

/// Fetches and caches an issuer's JWKS. Refreshes when the TTL lapses or when a
/// requested `kid` is absent (so key rotation is picked up without waiting out
/// the TTL). Cheap to share behind an `Arc`.
pub struct JwksCache {
    url: String,
    ttl: Duration,
    client: reqwest::Client,
    cache: RwLock<Option<Cached>>,
}

impl JwksCache {
    pub fn new(url: String, ttl: Duration) -> Self {
        Self {
            url,
            ttl,
            client: reqwest::Client::new(),
            cache: RwLock::new(None),
        }
    }

    /// A decoding key for `kid`, refreshing the cache on a miss (stale TTL or
    /// unknown `kid`). Errors map to `Unavailable` (transport) or
    /// `MalformedToken` (no such key after a fresh fetch).
    pub async fn decoding_key(&self, kid: &str) -> Result<DecodingKey, AuthError> {
        if let Some(key) = self.lookup_fresh(kid) {
            return Ok(key);
        }
        self.refresh().await?;
        self.lookup_any(kid)
            .ok_or_else(|| AuthError::MalformedToken(format!("no signing key for kid {kid}")))
    }

    /// Cache hit only when the entry is within TTL and holds the `kid`.
    fn lookup_fresh(&self, kid: &str) -> Option<DecodingKey> {
        let guard = self.cache.read().ok()?;
        let cached = guard.as_ref()?;
        if cached.fetched_at.elapsed() >= self.ttl {
            return None;
        }
        cached.keys.get(kid).cloned()
    }

    /// Lookup ignoring TTL (used right after a refresh).
    fn lookup_any(&self, kid: &str) -> Option<DecodingKey> {
        let guard = self.cache.read().ok()?;
        guard.as_ref()?.keys.get(kid).cloned()
    }

    async fn refresh(&self) -> Result<(), AuthError> {
        let doc: serde_json::Value = self
            .client
            .get(&self.url)
            .send()
            .await
            .map_err(|e| AuthError::Unavailable(format!("fetching JWKS: {e}")))?
            .error_for_status()
            .map_err(|e| AuthError::Unavailable(format!("JWKS endpoint: {e}")))?
            .json()
            .await
            .map_err(|e| AuthError::Unavailable(format!("decoding JWKS: {e}")))?;
        let keys = parse_jwks(&doc)?;
        if let Ok(mut guard) = self.cache.write() {
            *guard = Some(Cached {
                keys,
                fetched_at: Instant::now(),
            });
        }
        Ok(())
    }
}

/// Build a JWKS JSON document exposing `public` under `kid`, plus a non-RSA key
/// the parser must skip. Shared by the `jwks` and `workos` unit tests.
#[cfg(test)]
pub(crate) fn jwks_json(public: &rsa::RsaPublicKey, kid: &str) -> serde_json::Value {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use base64::Engine;
    use rsa::traits::PublicKeyParts;

    let n = URL_SAFE_NO_PAD.encode(public.n().to_bytes_be());
    let e = URL_SAFE_NO_PAD.encode(public.e().to_bytes_be());
    serde_json::json!({
        "keys": [
            { "kty": "RSA", "use": "sig", "alg": "RS256", "kid": kid, "n": n, "e": e },
            // A non-RSA key the parser must skip without erroring.
            { "kty": "oct", "kid": "ignore-me", "k": "c2VjcmV0" },
        ]
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rsa::{RsaPrivateKey, RsaPublicKey};

    #[test]
    fn parses_rsa_keys_and_skips_others() {
        let mut rng = rand::rngs::OsRng;
        let private = RsaPrivateKey::new(&mut rng, 2048).unwrap();
        let public = RsaPublicKey::from(&private);

        let keys = parse_jwks(&jwks_json(&public, "key-1")).unwrap();
        assert_eq!(keys.len(), 1, "only the RSA key should be parsed");
        assert!(keys.contains_key("key-1"));
        assert!(!keys.contains_key("ignore-me"));
    }

    #[test]
    fn empty_or_malformed_jwks() {
        assert!(parse_jwks(&serde_json::json!({ "keys": [] }))
            .unwrap()
            .is_empty());
        assert!(parse_jwks(&serde_json::json!({ "nope": true })).is_err());
    }
}
