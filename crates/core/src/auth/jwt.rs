//! BMS-issued session JWTs for the local provider (DES-007 §BMS-issued session
//! JWT). RS256, signed by a keypair generated at first startup and persisted to
//! disk; the public half is published as JWKS so the local provider verifies
//! its own tokens through the same path as a federated provider.

use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use chrono::{DateTime, Utc};
use jsonwebtoken::{decode, encode, Algorithm, DecodingKey, EncodingKey, Header, Validation};
use rsa::pkcs1::{DecodeRsaPrivateKey, EncodeRsaPrivateKey, EncodeRsaPublicKey, LineEnding};
use rsa::traits::PublicKeyParts;
use rsa::{RsaPrivateKey, RsaPublicKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::provider::AuthError;

/// `iss` claim of local session tokens — also the registry routing key.
pub const ISSUER: &str = "bms-local";
/// `aud` claim of local session tokens.
pub const AUDIENCE: &str = "bms-api";
const RSA_BITS: usize = 2048;

/// Claims carried by a local session JWT.
#[derive(Debug, Serialize, Deserialize)]
pub struct SessionClaims {
    pub iss: String,
    pub sub: String,
    pub aud: String,
    pub iat: i64,
    pub exp: i64,
    pub provider: String,
}

/// The RS256 signing keypair plus a precomputed JWKS document. Cheap to clone
/// is not required — held behind an `Arc` in app state.
pub struct SessionKeys {
    encoding: EncodingKey,
    decoding: DecodingKey,
    kid: String,
    jwks: serde_json::Value,
}

impl SessionKeys {
    /// Load the signing key from `path`, generating + persisting a new RSA
    /// keypair (0600) if the file does not exist.
    pub fn load_or_generate(path: &Path) -> Result<Self> {
        let private = if path.exists() {
            let pem = std::fs::read_to_string(path)
                .with_context(|| format!("reading signing key {}", path.display()))?;
            RsaPrivateKey::from_pkcs1_pem(&pem).context("parsing signing key PEM")?
        } else {
            tracing::info!(path = %path.display(), "generating local session signing key");
            let mut rng = rand::rngs::OsRng;
            let key = RsaPrivateKey::new(&mut rng, RSA_BITS).context("generating RSA key")?;
            let pem = key
                .to_pkcs1_pem(LineEnding::LF)
                .context("encoding key PEM")?;
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).ok();
            }
            std::fs::write(path, pem.as_bytes())
                .with_context(|| format!("writing signing key {}", path.display()))?;
            restrict_perms(path)?;
            key
        };
        Self::from_private(private)
    }

    fn from_private(private: RsaPrivateKey) -> Result<Self> {
        let public = RsaPublicKey::from(&private);
        let private_pem = private
            .to_pkcs1_pem(LineEnding::LF)
            .context("encoding private PEM")?;
        let public_pem = public
            .to_pkcs1_pem(LineEnding::LF)
            .context("encoding public PEM")?;

        let encoding =
            EncodingKey::from_rsa_pem(private_pem.as_bytes()).context("building EncodingKey")?;
        let decoding =
            DecodingKey::from_rsa_pem(public_pem.as_bytes()).context("building DecodingKey")?;

        let n = URL_SAFE_NO_PAD.encode(public.n().to_bytes_be());
        let e = URL_SAFE_NO_PAD.encode(public.e().to_bytes_be());
        // Stable key id derived from the modulus (so rotation can add a 2nd key).
        let kid = hex16(&Sha256::digest(public.n().to_bytes_be()));
        let jwks = serde_json::json!({
            "keys": [{
                "kty": "RSA", "use": "sig", "alg": "RS256", "kid": kid, "n": n, "e": e,
            }]
        });

        Ok(Self {
            encoding,
            decoding,
            kid,
            jwks,
        })
    }

    /// Issue a session token for `subject`, valid for `ttl`. Returns the token
    /// and its absolute expiry.
    pub fn issue(&self, subject: &str, ttl: Duration) -> Result<(String, DateTime<Utc>)> {
        let now = Utc::now();
        let exp = now + chrono::Duration::from_std(ttl).context("ttl out of range")?;
        let claims = SessionClaims {
            iss: ISSUER.to_string(),
            sub: subject.to_string(),
            aud: AUDIENCE.to_string(),
            iat: now.timestamp(),
            exp: exp.timestamp(),
            provider: "local".to_string(),
        };
        let mut header = Header::new(Algorithm::RS256);
        header.kid = Some(self.kid.clone());
        let token = encode(&header, &claims, &self.encoding).context("signing session JWT")?;
        Ok((token, exp))
    }

    /// Verify a token's signature + claims (`iss`, `aud`, `exp`).
    pub fn verify(&self, token: &str) -> Result<SessionClaims, AuthError> {
        let mut validation = Validation::new(Algorithm::RS256);
        validation.set_issuer(&[ISSUER]);
        validation.set_audience(&[AUDIENCE]);
        decode::<SessionClaims>(token, &self.decoding, &validation)
            .map(|data| data.claims)
            .map_err(|e| match e.kind() {
                jsonwebtoken::errors::ErrorKind::ExpiredSignature => AuthError::TokenExpired,
                _ => AuthError::MalformedToken(e.to_string()),
            })
    }

    /// The JWKS document served at `GET /v1/auth/local/jwks`.
    pub fn jwks(&self) -> &serde_json::Value {
        &self.jwks
    }
}

fn hex16(bytes: &[u8]) -> String {
    bytes.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

#[cfg(unix)]
fn restrict_perms(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
        .context("restricting signing-key permissions")
}

#[cfg(not(unix))]
fn restrict_perms(_path: &Path) -> Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys() -> SessionKeys {
        let mut rng = rand::rngs::OsRng;
        let key = RsaPrivateKey::new(&mut rng, RSA_BITS).unwrap();
        SessionKeys::from_private(key).unwrap()
    }

    #[test]
    fn issue_then_verify_round_trips() {
        let keys = keys();
        let (token, _exp) = keys.issue("esteban", Duration::from_secs(3600)).unwrap();
        let claims = keys.verify(&token).unwrap();
        assert_eq!(claims.sub, "esteban");
        assert_eq!(claims.iss, ISSUER);
        assert_eq!(claims.aud, AUDIENCE);
    }

    #[test]
    fn tampered_token_is_rejected() {
        let keys = keys();
        let (token, _) = keys.issue("x", Duration::from_secs(3600)).unwrap();
        let mut bad = token.clone();
        bad.push('x');
        assert!(keys.verify(&bad).is_err());
    }

    #[test]
    fn jwks_exposes_the_public_key() {
        let keys = keys();
        let jwks = keys.jwks();
        let k = &jwks["keys"][0];
        assert_eq!(k["kty"], "RSA");
        assert_eq!(k["alg"], "RS256");
        assert!(k["n"].as_str().unwrap().len() > 100);
    }
}
