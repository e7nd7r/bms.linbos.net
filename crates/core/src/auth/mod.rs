//! Authentication: the multi-provider identity layer (DES-007).
//!
//! - [`provider`] — the `IdentityProvider` trait + shared types.
//! - [`registry`] — routes tokens (by `iss`) and logins (by `providerId`).
//! - [`local`] — the always-on local password provider.
//! - [`workos`] — the WorkOS federation provider (JWKS-verified bearer tokens).
//! - [`jwks`] — OIDC JWKS fetch + cache shared by federated providers.
//! - [`credential`] — `:LocalCredential` persistence.
//! - [`password`] — policy + Argon2id hashing.
//! - [`lockout`] — exponential lockout schedule.
//! - [`jwt`] — RS256 session-token signing/verification + JWKS.
//! - [`authenticator`] — bridges the registry to the request-time `AuthContext`.
//!
//! Authorization (roles, guards, the `AuthContext`) lives in [`crate::api::auth`].

pub mod authenticator;
pub mod credential;
pub mod jwks;
pub mod jwt;
pub mod local;
pub mod lockout;
pub mod password;
pub mod provider;
pub mod registry;
pub mod workos;
