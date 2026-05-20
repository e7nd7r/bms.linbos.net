//! Legacy MySQL source (`linbos-catalog-db`). Read-only.

use anyhow::{Context, Result};
use mysql_async::prelude::*;
use mysql_async::{OptsBuilder, Pool, Row};

fn env(key: &str, default: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| default.to_string())
}

pub struct Source {
    pool: Pool,
}

impl Source {
    pub async fn from_env() -> Result<Self> {
        let opts = OptsBuilder::default()
            .ip_or_hostname(env("MYSQL_HOST", "127.0.0.1"))
            .tcp_port(env("MYSQL_PORT", "3306").parse().unwrap_or(3306))
            .user(Some(env("MYSQL_USER", "root")))
            .pass(Some(env("MYSQL_PASSWORD", "root")))
            .db_name(Some(env("MYSQL_DB", "linbos-catalog-db")));
        let pool = Pool::new(opts);
        // Fail fast if the source is unreachable.
        let mut conn = pool
            .get_conn()
            .await
            .context("connecting to MySQL source (is `linbos-mysql` up?)")?;
        let _: Option<i64> = conn.query_first("SELECT 1").await?;
        drop(conn);
        Ok(Self { pool })
    }

    /// Run a read query and return all rows.
    pub async fn rows(&self, sql: &str) -> Result<Vec<Row>> {
        let mut conn = self.pool.get_conn().await?;
        let rows: Vec<Row> = conn.query(sql).await?;
        Ok(rows)
    }

    /// `SELECT COUNT(*)` helper.
    pub async fn count(&self, table: &str) -> Result<i64> {
        let mut conn = self.pool.get_conn().await?;
        let n: Option<i64> = conn
            .query_first(format!("SELECT COUNT(*) FROM `{table}`"))
            .await?;
        Ok(n.unwrap_or(0))
    }

    /// Run a query returning a single integer scalar (e.g. a filtered count).
    pub async fn scalar_i64(&self, sql: &str) -> Result<i64> {
        let mut conn = self.pool.get_conn().await?;
        let n: Option<i64> = conn.query_first(sql).await?;
        Ok(n.unwrap_or(0))
    }
}

/// Read a column as an optional trimmed-non-empty `String`. Type-conversion
/// failures (mixed legacy data — e.g. ints stored as bytes) → `None` instead
/// of a panic.
pub fn cell(row: &Row, col: &str) -> Option<String> {
    row.get_opt::<Option<String>, &str>(col)
        .and_then(|r| r.ok())
        .flatten()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Read an integer-ish column (e.g. `Published`). Legacy MySQL is messy —
/// some int columns hold empty strings (`Bytes("")`); treat conversion
/// failures and empty values as `None` rather than panicking.
pub fn cell_i64(row: &Row, col: &str) -> Option<i64> {
    row.get_opt::<Option<i64>, &str>(col)
        .and_then(|r| r.ok())
        .flatten()
}
