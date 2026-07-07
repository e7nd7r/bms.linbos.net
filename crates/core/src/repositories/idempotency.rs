//! Idempotency-key persistence (DES-004 §7). A `:IdempotencyKey` records a
//! client-supplied key alongside a signature of the request payload and the
//! serialised result, so a retried mutation is safe: the same key with the same
//! payload replays the original result, and the same key with a *different*
//! payload is a conflict.
//!
//! Operational subgraph — no edges to catalogue entities (like `:User`). The
//! lookup/record calls run **inside the mutation's transaction** so the key is
//! committed atomically with the write it guards; a rolled-back mutation leaves
//! no key behind and is retried cleanly.

use anyhow::{Context as _, Result};
use neo4rs::{query, Graph, Txn};

/// A previously-recorded idempotent request: the payload signature it was first
/// issued with, and the serialised result to replay.
pub struct StoredIdempotency {
    pub request_sig: String,
    pub result_json: String,
}

/// Stateless helper over the `:IdempotencyKey` operational subgraph. The methods
/// that participate in a mutation take the mutation's [`Txn`]; constraint
/// creation (a schema command) runs on the pool at startup.
pub struct IdempotencyRepo;

impl IdempotencyRepo {
    /// Idempotently (re)create the `:IdempotencyKey` uniqueness constraint so the
    /// API is self-sufficient on a DB the migration never touched.
    pub async fn ensure_constraints(graph: &Graph) -> Result<()> {
        graph
            .run(query(
                "CREATE CONSTRAINT idempotency_key_unique IF NOT EXISTS \
                 FOR (k:IdempotencyKey) REQUIRE k.key IS UNIQUE",
            ))
            .await
            .context("creating :IdempotencyKey constraint")?;
        Ok(())
    }

    /// Look up a prior request by key (within the mutation's transaction).
    pub async fn lookup(txn: &mut Txn, key: &str) -> Result<Option<StoredIdempotency>> {
        let mut stream = txn
            .execute(
                query(
                    "MATCH (k:IdempotencyKey {key: $key}) \
                     RETURN k.requestSig AS sig, k.resultJson AS result",
                )
                .param("key", key),
            )
            .await?;
        Ok(match stream.next(txn.handle()).await? {
            Some(row) => Some(StoredIdempotency {
                request_sig: row.get("sig")?,
                result_json: row.get("result")?,
            }),
            None => None,
        })
    }

    /// Record a completed request (within the mutation's transaction). The unique
    /// constraint is the backstop against a concurrent double-write.
    pub async fn record(
        txn: &mut Txn,
        key: &str,
        request_sig: &str,
        result_json: &str,
        caller: &str,
    ) -> Result<()> {
        txn.run(
            query(
                "CREATE (k:IdempotencyKey {key: $key, requestSig: $sig, \
                     resultJson: $result, createdAt: datetime(), createdBy: $by})",
            )
            .param("key", key)
            .param("sig", request_sig)
            .param("result", result_json)
            .param("by", caller),
        )
        .await?;
        Ok(())
    }
}
