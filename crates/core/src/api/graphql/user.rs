//! User-management GraphQL surface (DES-007 §User-management GraphQL). Lives in
//! `bms-core`; merged into the root schema by `app`.
//!
//! F2-01 scope: `me` / `user` / `users` queries + `createUser` /
//! `updateUserRole` / `setUserStatus` mutations, all role-guarded, with the
//! self-edit + last-admin protections. `User` does not yet implement the `Node`
//! interface — that interface is established in F3.

use async_graphql::connection::{Connection, Edge, EmptyFields};
use async_graphql::{Context, Error, ErrorExtensions, Object, Result, ID};
use chrono::{DateTime, Utc};
use neo4rs::Graph;

use crate::api::auth::{admin, authenticated, coded_error, codes, AuthContext};
use crate::auth::credential::LocalCredentialRepo;
use crate::auth::password;
use crate::domain::user::{Role, User, UserStatus};
use crate::repositories::user::{NewUser, UserRepo};

const LOCAL_PROVIDER: &str = "local";

const ID_PREFIX: &str = "user_";
const DEFAULT_PAGE: i32 = 20;
const MAX_PAGE: i32 = 100;

/// Type-prefixed global ID for a user (`user_<ULID>`, DES-004 §2).
fn encode_id(user_id: &str) -> ID {
    ID(format!("{ID_PREFIX}{user_id}"))
}

/// Unwrap a `user_<ULID>` global ID back to the bare ULID.
fn decode_id(id: &ID) -> Result<String> {
    id.as_str()
        .strip_prefix(ID_PREFIX)
        .map(str::to_owned)
        .ok_or_else(|| coded_error(codes::NOT_FOUND, "not a valid user id"))
}

/// Pull the shared Neo4j pool out of the schema data.
fn graph<'a>(ctx: &Context<'a>) -> Result<&'a Graph> {
    ctx.data::<Graph>()
        .map_err(|_| coded_error("INTERNAL", "database unavailable"))
}

/// Require an authenticated caller, returning their [`AuthContext`].
fn caller<'a>(ctx: &Context<'a>) -> Result<&'a AuthContext> {
    ctx.data_opt::<AuthContext>()
        .ok_or_else(|| coded_error(codes::UNAUTHORIZED, "authentication required"))
}

/// GraphQL `User` — wraps the domain record and applies the admin-only
/// visibility rule on `subject`.
pub struct UserObject(pub User);

#[Object(name = "User")]
impl UserObject {
    async fn id(&self) -> ID {
        encode_id(&self.0.user_id)
    }

    /// Which identity provider authenticates this user.
    async fn provider_id(&self) -> &str {
        &self.0.provider_id
    }

    /// Provider-specific subject — **admin-only** (null for other callers).
    async fn subject(&self, ctx: &Context<'_>) -> Option<&str> {
        match ctx.data_opt::<AuthContext>() {
            Some(a) if a.has_role(Role::Admin) => Some(self.0.subject.as_str()),
            _ => None,
        }
    }

    async fn email(&self) -> &str {
        &self.0.email
    }

    async fn display_name(&self) -> &str {
        &self.0.display_name
    }

    async fn role(&self) -> Role {
        self.0.role
    }

    async fn status(&self) -> UserStatus {
        self.0.status
    }

    async fn created_at(&self) -> DateTime<Utc> {
        self.0.created_at
    }

    async fn last_seen_at(&self) -> Option<DateTime<Utc>> {
        self.0.last_seen_at
    }
}

/// Input for `createUser` (DES-007). For `providerId = 'local'` the admin sets a
/// password separately via `setUserPassword` (F2-02).
#[derive(async_graphql::InputObject)]
pub struct CreateUserInput {
    pub provider_id: String,
    pub subject: String,
    pub email: String,
    pub display_name: String,
    pub role: Role,
}

/// User-management queries. Merged into the root `Query`.
#[derive(Default)]
pub struct UserQuery;

#[Object]
impl UserQuery {
    /// The current authenticated user (any role).
    #[graphql(guard = "authenticated()")]
    async fn me(&self, ctx: &Context<'_>) -> Result<UserObject> {
        let auth = caller(ctx)?;
        UserRepo::new(graph(ctx)?)
            .find_by_id(&auth.user_id)
            .await
            .map_err(internal)?
            .map(UserObject)
            .ok_or_else(|| coded_error(codes::NOT_FOUND, "current user not found"))
    }

    /// Look up a single user by global ID (ADMIN).
    #[graphql(guard = "admin()")]
    async fn user(&self, ctx: &Context<'_>, id: ID) -> Result<Option<UserObject>> {
        let user_id = decode_id(&id)?;
        Ok(UserRepo::new(graph(ctx)?)
            .find_by_id(&user_id)
            .await
            .map_err(internal)?
            .map(UserObject))
    }

    /// Paginated user list (ADMIN). Relay forward pagination (DES-004 §3).
    #[graphql(guard = "admin()")]
    async fn users(
        &self,
        ctx: &Context<'_>,
        first: Option<i32>,
        after: Option<String>,
    ) -> Result<Connection<String, UserObject, EmptyFields, EmptyFields>> {
        let limit = first.unwrap_or(DEFAULT_PAGE).clamp(1, MAX_PAGE) as i64;
        let start = match after {
            Some(c) => {
                c.parse::<i64>()
                    .map_err(|_| coded_error(codes::NOT_FOUND, "invalid cursor"))?
                    + 1
            }
            None => 0,
        };

        let (users, total) = UserRepo::new(graph(ctx)?)
            .list_page(limit, start)
            .await
            .map_err(internal)?;

        let has_next = start + (users.len() as i64) < total;
        let has_prev = start > 0;
        let mut conn = Connection::new(has_prev, has_next);
        for (i, u) in users.into_iter().enumerate() {
            let cursor = (start + i as i64).to_string();
            conn.edges.push(Edge::new(cursor, UserObject(u)));
        }
        Ok(conn)
    }
}

/// User-management mutations. Merged into the root `Mutation`.
#[derive(Default)]
pub struct UserMutation;

#[Object]
impl UserMutation {
    /// Create a user (ADMIN). Rejects a duplicate `(providerId, subject)`.
    #[graphql(guard = "admin()")]
    async fn create_user(&self, ctx: &Context<'_>, input: CreateUserInput) -> Result<UserObject> {
        let auth = caller(ctx)?;
        let repo = UserRepo::new(graph(ctx)?);

        if repo
            .find_by_provider_subject(&input.provider_id, &input.subject)
            .await
            .map_err(internal)?
            .is_some()
        {
            return Err(coded_error(
                codes::FORBIDDEN,
                "a user with this provider and subject already exists",
            ));
        }

        let user = repo
            .create(
                NewUser {
                    provider_id: &input.provider_id,
                    subject: &input.subject,
                    email: &input.email,
                    display_name: &input.display_name,
                    role: input.role,
                },
                &auth.user_id,
            )
            .await
            .map_err(internal)?;
        Ok(UserObject(user))
    }

    /// Change a user's role (ADMIN). Admins cannot demote themselves, nor demote
    /// the last active admin (DES-007 §Self-edit guards).
    #[graphql(guard = "admin()")]
    async fn update_user_role(&self, ctx: &Context<'_>, id: ID, role: Role) -> Result<UserObject> {
        let auth = caller(ctx)?;
        let user_id = decode_id(&id)?;
        let repo = UserRepo::new(graph(ctx)?);

        let target = repo
            .find_by_id(&user_id)
            .await
            .map_err(internal)?
            .ok_or_else(|| coded_error(codes::NOT_FOUND, "user not found"))?;

        if role < Role::Admin {
            guard_admin_demotion(&repo, &target, &auth.user_id).await?;
        }

        repo.update_role(&user_id, role, &auth.user_id)
            .await
            .map_err(internal)?
            .map(UserObject)
            .ok_or_else(|| coded_error(codes::NOT_FOUND, "user not found"))
    }

    /// Enable/disable a user (ADMIN). Admins cannot disable themselves, nor
    /// disable the last active admin.
    #[graphql(guard = "admin()")]
    async fn set_user_status(
        &self,
        ctx: &Context<'_>,
        id: ID,
        status: UserStatus,
    ) -> Result<UserObject> {
        let auth = caller(ctx)?;
        let user_id = decode_id(&id)?;
        let repo = UserRepo::new(graph(ctx)?);

        let target = repo
            .find_by_id(&user_id)
            .await
            .map_err(internal)?
            .ok_or_else(|| coded_error(codes::NOT_FOUND, "user not found"))?;

        if status == UserStatus::Disabled {
            guard_admin_demotion(&repo, &target, &auth.user_id).await?;
        }

        repo.set_status(&user_id, status, &auth.user_id)
            .await
            .map_err(internal)?
            .map(UserObject)
            .ok_or_else(|| coded_error(codes::NOT_FOUND, "user not found"))
    }

    /// Change the caller's own password (any role; local users only). Requires
    /// the current password as a session-theft guardrail (DES-007 §Password
    /// mutations). Resets the lockout/failure counter via `set_password`.
    #[graphql(guard = "authenticated()")]
    async fn change_password(
        &self,
        ctx: &Context<'_>,
        current_password: String,
        new_password: String,
    ) -> Result<bool> {
        let auth = caller(ctx)?;
        if auth.provider_id != LOCAL_PROVIDER {
            return Err(coded_error(
                codes::NOT_LOCAL_USER,
                "only local users have a password",
            ));
        }
        let repo = LocalCredentialRepo::new(graph(ctx)?);
        let login = repo
            .find(&auth.subject)
            .await
            .map_err(internal)?
            .ok_or_else(|| coded_error(codes::NOT_LOCAL_USER, "no local credential to change"))?;

        if !password::verify(&current_password, &login.password_hash).map_err(internal)? {
            return Err(coded_error(
                codes::INVALID_CREDENTIALS,
                "current password is incorrect",
            ));
        }
        enforce_password_policy(&new_password)?;
        let hash = password::hash(&new_password).map_err(internal)?;
        repo.set_password(&auth.user_id, &hash, &auth.user_id)
            .await
            .map_err(internal)?;
        Ok(true)
    }

    /// Force-set a local user's password (ADMIN). For "forgot password" recovery;
    /// no current-password check (DES-007 §Password mutations). Rejects non-local
    /// users with `NOT_LOCAL_USER`.
    #[graphql(guard = "admin()")]
    async fn set_user_password(
        &self,
        ctx: &Context<'_>,
        id: ID,
        new_password: String,
    ) -> Result<bool> {
        let auth = caller(ctx)?;
        let user_id = decode_id(&id)?;
        enforce_password_policy(&new_password)?;
        let hash = password::hash(&new_password).map_err(internal)?;
        let ok = LocalCredentialRepo::new(graph(ctx)?)
            .set_password(&user_id, &hash, &auth.user_id)
            .await
            .map_err(internal)?;
        if !ok {
            return Err(coded_error(
                codes::NOT_LOCAL_USER,
                "no local user with that id",
            ));
        }
        Ok(true)
    }
}

/// Enforce the password policy, mapping a rejection to `PASSWORD_TOO_WEAK` with a
/// machine-readable `reason` extension (`length` / `weak`) per DES-007.
fn enforce_password_policy(pw: &str) -> Result<()> {
    password::validate(pw).map_err(|e| {
        let (msg, reason) = (e.to_string(), e.reason());
        Error::new(msg).extend_with(|_, ext| {
            ext.set("code", codes::PASSWORD_TOO_WEAK);
            ext.set("reason", reason);
        })
    })
}

/// Refuse a demotion/disable that would lock out admin access: the caller
/// editing themselves, or removing the last active admin.
async fn guard_admin_demotion(repo: &UserRepo<'_>, target: &User, caller_id: &str) -> Result<()> {
    if target.user_id == caller_id {
        return Err(coded_error(
            codes::SELF_DEMOTION_FORBIDDEN,
            "an admin cannot demote or disable themselves",
        ));
    }
    let is_active_admin = target.role == Role::Admin && target.status == UserStatus::Active;
    if is_active_admin && repo.count_active_admins().await.map_err(internal)? <= 1 {
        return Err(coded_error(
            codes::FORBIDDEN,
            "cannot demote or disable the last active admin",
        ));
    }
    Ok(())
}

/// Map an internal repository error to an opaque GraphQL error (no leakage).
fn internal(e: anyhow::Error) -> async_graphql::Error {
    tracing::error!(error = ?e, "user repository error");
    coded_error("INTERNAL", "internal error")
}
