//! `:User` persistence (DES-007 §Authorization). Operational subgraph — no
//! edges to catalogue entities.
//!
//! Datetimes are read back as ISO-8601 strings via Cypher `toString(...)` and
//! parsed to `chrono`, sidestepping driver-specific temporal types. Mutations
//! apply audit-by-stamp (`createdBy`/`updatedBy`/`updatedAt`) consistent with
//! the rest of the graph (DES-002.002).

use anyhow::{Context as _, Result};
use chrono::{DateTime, Utc};
use neo4rs::{query, Graph, Row};
use ulid::Ulid;

use crate::domain::user::{Role, User, UserStatus};

/// Cypher RETURN projection shared by every read. Bound to alias `u`.
const RETURN_USER: &str = "RETURN u.userId AS userId, u.providerId AS providerId, \
     u.subject AS subject, u.email AS email, u.displayName AS displayName, \
     u.role AS role, u.status AS status, toString(u.createdAt) AS createdAt, \
     toString(u.lastSeenAt) AS lastSeenAt";

/// Thin repository over a shared Neo4j pool.
pub struct UserRepo<'a> {
    graph: &'a Graph,
}

impl<'a> UserRepo<'a> {
    pub fn new(graph: &'a Graph) -> Self {
        Self { graph }
    }

    /// Idempotently (re)create the `:User` uniqueness constraints so the API is
    /// self-sufficient even on a DB the migration never touched (DES-007).
    pub async fn ensure_constraints(&self) -> Result<()> {
        for stmt in [
            "CREATE CONSTRAINT user_id_unique IF NOT EXISTS FOR (u:User) REQUIRE u.userId IS UNIQUE",
            "CREATE CONSTRAINT user_provider_subject_unique IF NOT EXISTS \
             FOR (u:User) REQUIRE (u.providerId, u.subject) IS UNIQUE",
        ] {
            self.graph
                .run(query(stmt))
                .await
                .context("creating :User constraint")?;
        }
        Ok(())
    }

    pub async fn find_by_id(&self, user_id: &str) -> Result<Option<User>> {
        let cypher = format!("MATCH (u:User {{userId: $id}}) {RETURN_USER}");
        self.one(query(&cypher).param("id", user_id)).await
    }

    pub async fn find_by_provider_subject(
        &self,
        provider_id: &str,
        subject: &str,
    ) -> Result<Option<User>> {
        let cypher = format!("MATCH (u:User {{providerId: $pid, subject: $subj}}) {RETURN_USER}");
        self.one(
            query(&cypher)
                .param("pid", provider_id)
                .param("subj", subject),
        )
        .await
    }

    /// Stamp `lastSeenAt = now()` on a successful authentication. Not audit-by-
    /// stamp (no actor) — just a liveness timestamp.
    pub async fn touch_last_seen(&self, user_id: &str) -> Result<()> {
        self.graph
            .run(
                query("MATCH (u:User {userId: $id}) SET u.lastSeenAt = datetime()")
                    .param("id", user_id),
            )
            .await?;
        Ok(())
    }

    /// One page ordered by `userId` (a ULID, so lexicographic == chronological),
    /// plus the total count for the connection's `pageInfo`.
    pub async fn list_page(&self, limit: i64, offset: i64) -> Result<(Vec<User>, i64)> {
        let total = self
            .scalar_i64("MATCH (u:User) RETURN count(u) AS c", "c")
            .await?;
        let cypher = format!(
            "MATCH (u:User) WITH u ORDER BY u.userId ASC SKIP $skip LIMIT $limit {RETURN_USER}"
        );
        let mut stream = self
            .graph
            .execute(query(&cypher).param("skip", offset).param("limit", limit))
            .await?;
        let mut users = Vec::new();
        while let Some(row) = stream.next().await? {
            users.push(row_to_user(&row)?);
        }
        Ok((users, total))
    }

    pub async fn count_active_admins(&self) -> Result<i64> {
        self.scalar_i64(
            "MATCH (u:User {role: 'ADMIN', status: 'ACTIVE'}) RETURN count(u) AS c",
            "c",
        )
        .await
    }

    /// Create a `:User`. Caller must have checked uniqueness first (the
    /// constraint is the backstop). Stamps `createdBy`/`updatedBy` = `caller`.
    pub async fn create(&self, new: NewUser<'_>, caller: &str) -> Result<User> {
        let user_id = Ulid::new().to_string();
        let cypher = format!(
            "CREATE (u:User {{userId: $id, providerId: $pid, subject: $subj, \
                 email: $email, displayName: $name, role: $role, status: 'ACTIVE', \
                 createdAt: datetime(), lastSeenAt: null, \
                 createdBy: $by, updatedBy: $by, updatedAt: datetime()}}) \
             {RETURN_USER}"
        );
        self.one(
            query(&cypher)
                .param("id", user_id)
                .param("pid", new.provider_id)
                .param("subj", new.subject)
                .param("email", new.email)
                .param("name", new.display_name)
                .param("role", new.role.as_stored())
                .param("by", caller),
        )
        .await?
        .context("user vanished immediately after CREATE")
    }

    pub async fn update_role(&self, id: &str, role: Role, caller: &str) -> Result<Option<User>> {
        let cypher = format!(
            "MATCH (u:User {{userId: $id}}) \
             SET u.role = $role, u.updatedBy = $by, u.updatedAt = datetime() {RETURN_USER}"
        );
        self.one(
            query(&cypher)
                .param("id", id)
                .param("role", role.as_stored())
                .param("by", caller),
        )
        .await
    }

    pub async fn set_status(
        &self,
        id: &str,
        status: UserStatus,
        caller: &str,
    ) -> Result<Option<User>> {
        let cypher = format!(
            "MATCH (u:User {{userId: $id}}) \
             SET u.status = $status, u.updatedBy = $by, u.updatedAt = datetime() {RETURN_USER}"
        );
        self.one(
            query(&cypher)
                .param("id", id)
                .param("status", status.as_stored())
                .param("by", caller),
        )
        .await
    }

    // --- helpers ---

    async fn one(&self, q: neo4rs::Query) -> Result<Option<User>> {
        let mut stream = self.graph.execute(q).await?;
        match stream.next().await? {
            Some(row) => Ok(Some(row_to_user(&row)?)),
            None => Ok(None),
        }
    }

    async fn scalar_i64(&self, cypher: &str, alias: &str) -> Result<i64> {
        let mut stream = self.graph.execute(query(cypher)).await?;
        match stream.next().await? {
            Some(row) => Ok(row.get::<i64>(alias)?),
            None => Ok(0),
        }
    }
}

/// Fields needed to create a user (the password, for local users, is set
/// separately in F2-02).
pub struct NewUser<'a> {
    pub provider_id: &'a str,
    pub subject: &'a str,
    pub email: &'a str,
    pub display_name: &'a str,
    pub role: Role,
}

fn parse_dt(s: &str) -> Result<DateTime<Utc>> {
    Ok(DateTime::parse_from_rfc3339(s)
        .with_context(|| format!("parsing datetime {s:?}"))?
        .with_timezone(&Utc))
}

fn row_to_user(row: &Row) -> Result<User> {
    let role_s: String = row.get("role")?;
    let status_s: String = row.get("status")?;
    let created_s: String = row.get("createdAt")?;
    let last_seen_s: Option<String> = row.get("lastSeenAt")?;
    Ok(User {
        user_id: row.get("userId")?,
        provider_id: row.get("providerId")?,
        subject: row.get("subject")?,
        email: row.get("email")?,
        display_name: row.get("displayName")?,
        role: Role::from_stored(&role_s)
            .with_context(|| format!("unknown stored role {role_s:?}"))?,
        status: UserStatus::from_stored(&status_s)
            .with_context(|| format!("unknown stored status {status_s:?}"))?,
        created_at: parse_dt(&created_s)?,
        last_seen_at: last_seen_s.as_deref().map(parse_dt).transpose()?,
    })
}
