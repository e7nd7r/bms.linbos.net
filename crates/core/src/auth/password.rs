//! Password policy + Argon2id hashing (DES-007 §Password policy / §Hashing).
//!
//! Policy: min length 12, no max, no composition rules, and a strength floor
//! enforced by [`zxcvbn`] — which bundles the common-password / dictionary
//! frequency lists and detects keyboard walks, repeats, l33t and dates, so we
//! don't hand-maintain a blocklist. Hashing: Argon2id at the OWASP-2023 minimum
//! (m=19456, t=2, p=1), parameters self-describing in the hash string so they
//! can be tightened forward without breaking existing hashes.

use argon2::password_hash::rand_core::OsRng;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::{Algorithm, Argon2, Params, Version};
use zxcvbn::{zxcvbn, Score};

/// Minimum password length (DES-007).
pub const MIN_LENGTH: usize = 12;

/// Minimum acceptable zxcvbn score (0–4). `Three` = "safely unguessable;
/// moderate protection from offline slow-hash scenarios".
const MIN_SCORE: Score = Score::Three;

/// A password-policy rejection. `reason()` is surfaced in
/// `details.reason` alongside `PASSWORD_TOO_WEAK` (DES-007).
#[derive(thiserror::Error, Debug, PartialEq, Eq)]
pub enum PasswordError {
    #[error("password must be at least {MIN_LENGTH} characters")]
    TooShort,
    #[error("password is too weak or too common")]
    TooWeak,
}

impl PasswordError {
    pub fn reason(&self) -> &'static str {
        match self {
            PasswordError::TooShort => "length",
            PasswordError::TooWeak => "weak",
        }
    }
}

/// Enforce the password policy (DES-007). Call before hashing.
pub fn validate(password: &str) -> Result<(), PasswordError> {
    if password.chars().count() < MIN_LENGTH {
        return Err(PasswordError::TooShort);
    }
    if zxcvbn(password, &[]).score() < MIN_SCORE {
        return Err(PasswordError::TooWeak);
    }
    Ok(())
}

/// OWASP-2023 minimum Argon2id parameters.
fn argon2() -> Argon2<'static> {
    let params = Params::new(19_456, 2, 1, None).expect("valid Argon2 params");
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
}

/// Hash a password with a fresh random salt. The returned PHC string encodes
/// the algorithm + parameters + salt.
pub fn hash(password: &str) -> anyhow::Result<String> {
    let salt = SaltString::generate(&mut OsRng);
    let hash = argon2()
        .hash_password(password.as_bytes(), &salt)
        .map_err(|e| anyhow::anyhow!("argon2 hash failed: {e}"))?;
    Ok(hash.to_string())
}

/// Verify a password against a stored PHC hash string. `false` on mismatch;
/// `Err` only if the stored hash is unparseable.
pub fn verify(password: &str, phc: &str) -> anyhow::Result<bool> {
    let parsed = PasswordHash::new(phc).map_err(|e| anyhow::anyhow!("bad stored hash: {e}"))?;
    Ok(argon2()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_short_and_weak() {
        assert_eq!(validate("short"), Err(PasswordError::TooShort));
        // 12+ chars but trivially guessable (sequential digits).
        assert_eq!(validate("123456789012"), Err(PasswordError::TooWeak));
        assert!(validate("a-perfectly-fine-passphrase").is_ok());
    }

    #[test]
    fn hash_then_verify_round_trips() {
        let phc = hash("a-perfectly-fine-passphrase").unwrap();
        assert!(phc.starts_with("$argon2id$"));
        assert!(verify("a-perfectly-fine-passphrase", &phc).unwrap());
        assert!(!verify("the-wrong-passphrase", &phc).unwrap());
    }
}
