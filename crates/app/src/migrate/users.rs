//! Operational subgraph: `:User` + `:LocalCredential` (DES-002.002, F0-04).
//!
//! These nodes are NOT catalogue data — they back the auth layer (DES-007).
//! The ETL only sets up the schema and creates the **dataset-owner `:User`**
//! used as the `createdBy` / `updatedBy` attribution for every record the
//! migration produces.
//!
//! ## The dataset owner
//!
//! The Linbos / Cerambícidos catalogue belongs to **Felipe Arturo Noguera**
//! (Instituto de Biología, UNAM — `fnoguera@unam.mx`). Migrated rows are
//! attributed to him, not to an anonymous "system" sentinel, because he is
//! the real curator. His `:User` exists at a reserved ULID so the userId
//! string is constant across runs and is the value every other concern
//! stamps into `createdBy` / `updatedBy` (see `DATASET_OWNER_USER_ID`).
//!
//! **Identity-provider binding is deferred.** Felipe's `:User` ships with
//! `providerId = 'pending'`. When the API later wires WorkOS / local
//! password / etc., an admin operation updates `(providerId, subject)` to
//! the real values. This is a pragmatic bend on the DES-007 (providerId,
//! subject) immutability principle — justified because he's a known real
//! person, not a sentinel, and the binding to a real provider just hasn't
//! been decided yet.
//!
//! ## Schema + lifecycle
//!
//! Schema (constraints) lands at the **start** of the migration so any
//! later MERGE can rely on them. The actual `:User` row + `:IS_PERSON` edge
//! to Felipe's catalogue `:Person` are written at the **end** of migration,
//! after the People concern has created the `:Person` row that the edge
//! points at.

use super::sink::{cypher, Sink};
use anyhow::Result;

/// Reserved ULID for Felipe Arturo Noguera's `:User` row. Constant across
/// runs so every `createdBy` / `updatedBy` stamp resolves to the same row.
/// Curator-recognisable on sight: "fanogue" near the tail.
pub const DATASET_OWNER_USER_ID: &str = "01HMQ4F00000000000FANOGUE00";

const DATASET_OWNER_PERSON_CODE: &str = "felipe_a_noguera";
const DATASET_OWNER_SUBJECT: &str = "felipe_a_noguera";
const DATASET_OWNER_DISPLAY_NAME: &str = "Felipe Arturo Noguera";
const DATASET_OWNER_EMAIL: &str = "fnoguera@unam.mx";

/// Reset the operational subgraph and (re)create its constraints. Runs at
/// the **start** of `app migrate` — same DETACH DELETE pattern every other
/// concern uses on its own subgraph, so re-runs produce a clean state and
/// the ETL never carries old User/LocalCredential rows forward.
///
/// `createdBy` / `updatedBy` stamps written by later concerns are scalar
/// strings (not edges), so the dataset-owner `:User` row not yet existing
/// at stamp time is fine — `upsert_dataset_owner` creates it at the end.
pub async fn ensure_schema(neo: &Sink) -> Result<()> {
    neo.run(cypher(
        "MATCH (n) WHERE n:User OR n:LocalCredential DETACH DELETE n",
    ))
    .await?;

    for stmt in [
        "CREATE CONSTRAINT user_id_unique IF NOT EXISTS FOR (u:User) REQUIRE u.userId IS UNIQUE",
        "CREATE CONSTRAINT user_provider_subject_unique IF NOT EXISTS \
         FOR (u:User) REQUIRE (u.providerId, u.subject) IS UNIQUE",
        // `:LocalCredential` — only the bootstrap admin will have one; the
        // ETL itself doesn't create any. Constraint anyway so the schema is
        // ready before the API starts.
        "CREATE CONSTRAINT local_credential_owner IF NOT EXISTS \
         FOR ()-[r:HAS_LOCAL_CREDENTIAL]-() REQUIRE r.uid IS UNIQUE",
    ] {
        // The `local_credential_owner` form requires Neo4j 5.x relationship
        // constraints; if the deployed version doesn't support it we still
        // get the `:User` constraints applied.
        if let Err(e) = neo.run(cypher(stmt)).await {
            tracing::warn!(stmt, error = ?e, "constraint failed — continuing");
        }
    }
    Ok(())
}

/// Write the dataset-owner `:User` and its `:IS_PERSON` link to the
/// catalogue `:Person`. Runs at the **end** of `app migrate`, after the
/// People concern has populated the target `:Person`.
///
/// One Cypher query: MERGE the User, OPTIONAL MATCH the Person, conditional
/// MERGE the edge. Idempotent.
pub async fn upsert_dataset_owner(neo: &Sink) -> Result<()> {
    neo.run(
        cypher(
            "MERGE (u:User {userId: $uid})
             ON CREATE SET u.createdAt = datetime()
             SET u.providerId  = 'pending',
                 u.subject     = $subject,
                 u.email       = $email,
                 u.displayName = $name,
                 u.role        = 'ADMIN',
                 u.status      = 'ACTIVE',
                 u.lastSeenAt  = null
             WITH u
             OPTIONAL MATCH (p:Person {personCode: $code})
             FOREACH (_ IN CASE WHEN p IS NOT NULL THEN [1] ELSE [] END |
                MERGE (u)-[:IS_PERSON]->(p)
             )",
        )
        .param("uid", DATASET_OWNER_USER_ID)
        .param("subject", DATASET_OWNER_SUBJECT)
        .param("name", DATASET_OWNER_DISPLAY_NAME)
        .param("email", DATASET_OWNER_EMAIL)
        .param("code", DATASET_OWNER_PERSON_CODE),
    )
    .await?;

    tracing::info!(
        dataset_owner_user_id = DATASET_OWNER_USER_ID,
        person_code = DATASET_OWNER_PERSON_CODE,
        "operational subgraph: dataset-owner :User upserted"
    );
    Ok(())
}
