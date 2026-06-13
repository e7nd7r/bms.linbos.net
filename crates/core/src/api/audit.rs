//! Audit-by-stamp helper (DES-007 §Audit-by-stamp; DES-002.002).
//!
//! Every mutation resolver stamps who/when last touched a node, so "who changed
//! this record" is answerable without a full append-only audit log (a Non-Goal
//! in v1). This is the canonical clause domain mutations (F3) splice into their
//! Cypher; the `:User` repository bakes the equivalent inline.

/// Cypher `SET` clause stamping audit fields on `var`. Expects a bound
/// parameter `$caller` = the acting user's `userId` (from [`super::auth::AuthContext`]).
///
/// ```ignore
/// let cypher = format!("MATCH (s:Species {{taxonId:$id}}) {}", audit::stamp_set("s"));
/// graph.run(query(&cypher).param("id", id).param("caller", auth.user_id)).await?;
/// ```
pub fn stamp_set(var: &str) -> String {
    format!(
        "SET {var}.updatedBy = $caller, {var}.updatedAt = datetime(), \
         {var}.createdBy = coalesce({var}.createdBy, $caller), \
         {var}.createdAt = coalesce({var}.createdAt, datetime())"
    )
}
