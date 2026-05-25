//! Neo4j staging sink (DES-001: self-hosted Neo4j CE; `docker compose up neo4j`).

use anyhow::{Context, Result};
use neo4rs::{query, Graph, Query};

fn env(key: &str, default: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| default.to_string())
}

pub struct Sink {
    graph: Graph,
}

impl Sink {
    pub async fn from_env() -> Result<Self> {
        let uri = env("NEO4J_URI", "bolt://127.0.0.1:7687");
        let user = env("NEO4J_USER", "neo4j");
        let pass = env("NEO4J_PASSWORD", "devpassword");
        let graph = Graph::new(&uri, &user, &pass)
            .await
            .context("connecting to Neo4j (is `docker compose up neo4j` running?)")?;
        Ok(Self { graph })
    }

    /// Execute a write query, discarding any result rows.
    pub async fn run(&self, q: Query) -> Result<()> {
        self.graph.run(q).await.context("neo4j write failed")?;
        Ok(())
    }

    /// Execute `... RETURN <int_alias>` and return the single integer.
    pub async fn scalar_i64(&self, cypher: &str, alias: &str) -> Result<i64> {
        let mut stream = self.graph.execute(query(cypher)).await?;
        if let Some(row) = stream.next().await? {
            Ok(row.get::<i64>(alias)?)
        } else {
            Ok(0)
        }
    }

    /// Execute a query returning two string columns and collect them as pairs.
    /// (F0-06 dropped the cross-run preserve-by-legacyKey use case; helper
    /// retained — `#[allow(dead_code)]` — because the same pattern is likely
    /// to come back when F0-06b adds image-byte stable re-upload.)
    #[allow(dead_code)]
    pub async fn string_pairs(
        &self,
        cypher_query: &str,
        a: &str,
        b: &str,
    ) -> Result<Vec<(String, String)>> {
        let mut stream = self.graph.execute(query(cypher_query)).await?;
        let mut out = Vec::new();
        while let Some(row) = stream.next().await? {
            let av: String = row.get(a)?;
            let bv: String = row.get(b)?;
            out.push((av, bv));
        }
        Ok(out)
    }
}

pub use neo4rs::query as cypher;
