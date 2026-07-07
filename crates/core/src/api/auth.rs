//! Authorization primitives (DES-007): the request-scoped [`AuthContext`], the
//! async-graphql role [`guards`](RoleGuard), the [`Authenticator`] seam (a
//! deny-all placeholder in F2-01 — real verification lands in F2-02), the
//! machine-readable error codes, and the REST `require_role` check.

use async_graphql::{Context, Error, ErrorExtensions, Guard, Result};
use async_trait::async_trait;

use crate::domain::user::Role;

/// Machine-readable error codes surfaced in `errors[].extensions.code`
/// (DES-007 §Error codes / DES-004 §6 waterfall).
pub mod codes {
    pub const UNAUTHORIZED: &str = "UNAUTHORIZED";
    pub const FORBIDDEN: &str = "FORBIDDEN";
    pub const USER_NOT_PROVISIONED: &str = "USER_NOT_PROVISIONED";
    pub const USER_DISABLED: &str = "USER_DISABLED";
    pub const SELF_DEMOTION_FORBIDDEN: &str = "SELF_DEMOTION_FORBIDDEN";
    pub const NOT_FOUND: &str = "NOT_FOUND";
    // Mutation codes (DES-004 §6 waterfall).
    pub const IDEMPOTENCY_CONFLICT: &str = "IDEMPOTENCY_CONFLICT";
    pub const CANNOT_MERGE_SELF: &str = "CANNOT_MERGE_SELF";
    // Local-provider codes (DES-007 §Error codes).
    pub const INVALID_CREDENTIALS: &str = "INVALID_CREDENTIALS";
    pub const PASSWORD_TOO_WEAK: &str = "PASSWORD_TOO_WEAK";
    pub const NOT_LOCAL_USER: &str = "NOT_LOCAL_USER";
    pub const LOCKED_OUT: &str = "LOCKED_OUT";
}

/// Build an async-graphql error carrying a machine-readable `code` extension.
pub fn coded_error(code: &str, message: impl Into<String>) -> Error {
    let code = code.to_string();
    Error::new(message.into()).extend_with(move |_, e| e.set("code", code.clone()))
}

/// The authenticated caller, attached to the request once the auth middleware
/// resolves a token to an active `:User`. Absent ⇒ anonymous.
#[derive(Clone, Debug)]
pub struct AuthContext {
    pub user_id: String,
    pub provider_id: String,
    pub subject: String,
    pub role: Role,
}

impl AuthContext {
    /// True if the caller holds at least `required` (roles are totally ordered).
    pub fn has_role(&self, required: Role) -> bool {
        self.role >= required
    }
}

/// A valid token whose `:User` cannot be used (disabled, or not provisioned).
/// The auth middleware attaches this to the request so guards can surface the
/// precise code instead of a bare `UNAUTHORIZED`. Holds the error code.
#[derive(Clone, Debug)]
pub struct AuthRejection(pub &'static str);

// --- Authenticator seam ----------------------------------------------------

/// Outcome of resolving a bearer token.
#[derive(Debug)]
pub enum AuthOutcome {
    /// No token, or a token that no configured provider can verify.
    Anonymous,
    /// Verified token mapped to an active `:User`.
    Authenticated(AuthContext),
    /// Token verified, but the `:User` is unusable — carries the error code
    /// (`USER_DISABLED` / `USER_NOT_PROVISIONED`).
    Rejected(&'static str),
}

/// Resolves a bearer token to an [`AuthOutcome`]. The provider registry +
/// `:User` lookup live behind this in F2-02; F2-01 ships [`DenyAll`].
#[async_trait]
pub trait Authenticator: Send + Sync {
    async fn authenticate(&self, bearer: Option<&str>) -> AuthOutcome;
}

/// F2-01 placeholder: authenticates nothing. A present-but-unverifiable token
/// is treated as anonymous (logged), so `Query.capabilities` still works while
/// every guarded field/route is refused until F2-02 wires real verification.
pub struct DenyAll;

#[async_trait]
impl Authenticator for DenyAll {
    async fn authenticate(&self, bearer: Option<&str>) -> AuthOutcome {
        if bearer.is_some() {
            tracing::debug!(
                "bearer token present but no identity provider is configured (F2-01) — treating as anonymous"
            );
        }
        AuthOutcome::Anonymous
    }
}

// --- GraphQL guards --------------------------------------------------------

/// Field guard requiring at least a given [`Role`]. Reads [`AuthContext`] from
/// the request data: authenticated + sufficient ⇒ ok; authenticated + under
/// ⇒ `FORBIDDEN`; otherwise a precise [`AuthRejection`] code if present, else
/// `UNAUTHORIZED`.
pub struct RoleGuard(Role);

// async-graphql's `Guard` uses a native `async fn` (AFIT) — implement it
// directly, NOT via `#[async_trait]` (which would rewrite the signature).
impl Guard for RoleGuard {
    async fn check(&self, ctx: &Context<'_>) -> Result<()> {
        match ctx.data_opt::<AuthContext>() {
            Some(auth) if auth.has_role(self.0) => Ok(()),
            Some(_) => Err(coded_error(
                codes::FORBIDDEN,
                format!("requires role {} or higher", self.0.as_stored()),
            )),
            // No usable context: surface the precise rejection if the token was
            // valid-but-unusable, else a bare UNAUTHORIZED.
            None => match ctx.data_opt::<AuthRejection>() {
                Some(rej) => Err(coded_error(rej.0, "not authorized")),
                None => Err(coded_error(codes::UNAUTHORIZED, "authentication required")),
            },
        }
    }
}

/// Guard for fields that any authenticated caller may use (e.g. `Query.me`).
pub fn authenticated() -> RoleGuard {
    RoleGuard(Role::Viewer)
}

/// Guard requiring `EDITOR` or higher (domain mutations, uploads).
pub fn editor() -> RoleGuard {
    RoleGuard(Role::Editor)
}

/// Guard requiring `ADMIN` (user management, module-toggle admin).
pub fn admin() -> RoleGuard {
    RoleGuard(Role::Admin)
}

/// Guard that always passes — for the single public field, `Query.capabilities`
/// (DES-005 / DES-007 §Public endpoints).
pub struct Public;

impl Guard for Public {
    async fn check(&self, _ctx: &Context<'_>) -> Result<()> {
        Ok(())
    }
}

// --- REST authorization ----------------------------------------------------

/// REST role check (DES-007 §Enforcement — `require_role`). Returns the
/// `(http_status_code, error_code)` to surface on refusal, mirroring the
/// GraphQL guards. The axum middleware wiring lives in the `app` crate.
pub fn check_role(auth: Option<&AuthContext>, required: Role) -> Result<(), (u16, &'static str)> {
    match auth {
        None => Err((401, codes::UNAUTHORIZED)),
        Some(a) if a.has_role(required) => Ok(()),
        Some(_) => Err((403, codes::FORBIDDEN)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(role: Role) -> AuthContext {
        AuthContext {
            user_id: "u".into(),
            provider_id: "local".into(),
            subject: "s".into(),
            role,
        }
    }

    #[test]
    fn role_hierarchy_is_total() {
        assert!(Role::Admin > Role::Editor);
        assert!(Role::Editor > Role::Viewer);
        assert!(ctx(Role::Admin).has_role(Role::Editor));
        assert!(ctx(Role::Editor).has_role(Role::Editor));
        assert!(!ctx(Role::Viewer).has_role(Role::Editor));
    }

    #[test]
    fn check_role_maps_status_codes() {
        assert_eq!(
            check_role(None, Role::Viewer),
            Err((401, codes::UNAUTHORIZED))
        );
        assert_eq!(
            check_role(Some(&ctx(Role::Viewer)), Role::Admin),
            Err((403, codes::FORBIDDEN))
        );
        assert_eq!(check_role(Some(&ctx(Role::Admin)), Role::Admin), Ok(()));
    }
}
