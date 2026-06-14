//! `:LocalCredential` persistence (DES-007 §Storage). 1-to-1 with a local
//! `:User`; holds the Argon2id hash plus lockout state.

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use neo4rs::{query, Graph};

use crate::domain::user::{Role, UserStatus};

/// A local login candidate: the `:User` auth fields joined to its credential.
pub struct LocalLogin {
    pub user_id: String,
    pub role: Role,
    pub status: UserStatus,
    pub password_hash: String,
    pub failed_attempts: i64,
    pub locked_until: Option<DateTime<Utc>>,
}

pub struct LocalCredentialRepo<'a> {
    graph: &'a Graph,
}

impl<'a> LocalCredentialRepo<'a> {
    pub fn new(graph: &'a Graph) -> Self {
        Self { graph }
    }

    /// Load the credential + auth fields for a local username. `None` if there
    /// is no local user with that subject (callers must not distinguish this
    /// from a bad password — avoid username enumeration).
    pub async fn find(&self, username: &str) -> Result<Option<LocalLogin>> {
        let cypher = "MATCH (u:User {providerId:'local', subject:$username})\
                      -[:HAS_LOCAL_CREDENTIAL]->(c:LocalCredential)
             RETURN u.userId AS userId, u.role AS role, u.status AS status,
                    c.passwordHash AS hash, coalesce(c.failedAttempts, 0) AS failed,
                    toString(c.lockedUntil) AS lockedUntil";
        let mut stream = self
            .graph
            .execute(query(cypher).param("username", username))
            .await?;
        let Some(row) = stream.next().await? else {
            return Ok(None);
        };
        let role_s: String = row.get("role")?;
        let status_s: String = row.get("status")?;
        let locked: Option<String> = row.get("lockedUntil")?;
        Ok(Some(LocalLogin {
            user_id: row.get("userId")?,
            role: Role::from_stored(&role_s).context("bad stored role")?,
            status: UserStatus::from_stored(&status_s).context("bad stored status")?,
            password_hash: row.get("hash")?,
            failed_attempts: row.get("failed")?,
            locked_until: locked.as_deref().map(parse_dt).transpose()?,
        }))
    }

    /// Record a failed attempt: bump the counter and (re)apply the lockout.
    pub async fn record_failure(
        &self,
        user_id: &str,
        failed_attempts: i64,
        locked_until: Option<DateTime<Utc>>,
    ) -> Result<()> {
        let until = locked_until.map(|d| d.to_rfc3339()).unwrap_or_default();
        let cypher = "MATCH (u:User {userId:$id})-[:HAS_LOCAL_CREDENTIAL]->(c:LocalCredential)
             SET c.failedAttempts = $failed,
                 c.lockedUntil = CASE WHEN $until = '' THEN null ELSE datetime($until) END";
        self.graph
            .run(
                query(cypher)
                    .param("id", user_id)
                    .param("failed", failed_attempts)
                    .param("until", until),
            )
            .await?;
        Ok(())
    }

    /// Reset the failure counter + lockout after a successful login.
    pub async fn reset_failures(&self, user_id: &str) -> Result<()> {
        let cypher = "MATCH (u:User {userId:$id})-[:HAS_LOCAL_CREDENTIAL]->(c:LocalCredential)
             SET c.failedAttempts = 0, c.lockedUntil = null";
        self.graph.run(query(cypher).param("id", user_id)).await?;
        Ok(())
    }

    /// Set (or replace) a local user's password hash. Only touches users with
    /// `providerId = 'local'`; returns false if the user isn't local/found.
    pub async fn set_password(
        &self,
        user_id: &str,
        password_hash: &str,
        set_by: &str,
    ) -> Result<bool> {
        let cypher = "MATCH (u:User {userId:$id}) WHERE u.providerId = 'local'
             MERGE (u)-[:HAS_LOCAL_CREDENTIAL]->(c:LocalCredential)
             SET c.passwordHash = $hash, c.passwordAlgo = 'argon2id',
                 c.passwordSetAt = datetime(), c.passwordSetBy = $by,
                 c.failedAttempts = 0, c.lockedUntil = null
             RETURN count(c) AS c";
        let mut stream = self
            .graph
            .execute(
                query(cypher)
                    .param("id", user_id)
                    .param("hash", password_hash)
                    .param("by", set_by),
            )
            .await?;
        Ok(match stream.next().await? {
            Some(row) => row.get::<i64>("c")? > 0,
            None => false,
        })
    }

    /// Idempotently MERGE the break-glass admin + its credential (DES-007
    /// §Bootstrap admin). Existing rows are left untouched.
    pub async fn bootstrap_admin(
        &self,
        subject: &str,
        password_hash: &str,
        user_id: &str,
    ) -> Result<()> {
        let cypher = "MERGE (u:User {providerId:'local', subject:$subject})
             ON CREATE SET u.userId = $uid, u.role = 'ADMIN', u.status = 'ACTIVE',
                           u.email = $subject + '@local', u.displayName = $subject,
                           u.createdAt = datetime(), u.createdBy = $uid,
                           u.updatedBy = $uid, u.updatedAt = datetime(), u.lastSeenAt = null
             MERGE (u)-[:HAS_LOCAL_CREDENTIAL]->(c:LocalCredential)
             ON CREATE SET c.passwordHash = $hash, c.passwordAlgo = 'argon2id',
                           c.passwordSetAt = datetime(), c.passwordSetBy = $uid,
                           c.failedAttempts = 0, c.lockedUntil = null";
        self.graph
            .run(
                query(cypher)
                    .param("subject", subject)
                    .param("hash", password_hash)
                    .param("uid", user_id),
            )
            .await
            .context("bootstrapping local admin")?;
        Ok(())
    }
}

fn parse_dt(s: &str) -> Result<DateTime<Utc>> {
    Ok(DateTime::parse_from_rfc3339(s)?.with_timezone(&Utc))
}
