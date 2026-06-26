//! Small shared helpers for the entomology GraphQL surface: type-prefixed IDs,
//! cursor offsets, and building a forward Relay connection from a repo page
//! (the `limit + 1` / `has_more` shape — DES-004 §3).

use async_graphql::connection::{Connection, Edge, EmptyFields};
use async_graphql::{OutputType, Result, ID};
use bms_core::api::auth::{coded_error, codes};

pub const DEFAULT_PAGE: i32 = 20;
pub const MAX_PAGE: i32 = 100;

/// Page size from `first`, clamped to `[1, MAX_PAGE]`.
pub fn clamp_limit(first: Option<i32>) -> i64 {
    first.unwrap_or(DEFAULT_PAGE).clamp(1, MAX_PAGE) as i64
}

/// Type-prefixed global id (`<prefix><ulid>`).
pub fn encode_id(prefix: &str, id: &str) -> ID {
    ID(format!("{prefix}{id}"))
}

/// Strip a type prefix off a global id, erroring if it doesn't match.
pub fn decode_id(id: &ID, prefix: &str) -> Result<String> {
    id.as_str()
        .strip_prefix(prefix)
        .map(str::to_owned)
        .ok_or_else(|| coded_error(codes::NOT_FOUND, "not a valid id for this type"))
}

/// Decode an `Agent` global id — either a `person_` or a `group_` id — to its
/// bare ULID. Agent edges target the `:Agent` umbrella, so a filter argument may
/// carry either concrete prefix.
pub fn decode_agent_id(id: &ID) -> Result<String> {
    let s = id.as_str();
    s.strip_prefix("person_")
        .or_else(|| s.strip_prefix("group_"))
        .map(str::to_owned)
        .ok_or_else(|| coded_error(codes::NOT_FOUND, "not a valid Agent id"))
}

/// Decode a forward cursor (absolute offset) into the next start index.
pub fn decode_offset(after: Option<&str>) -> Result<i64> {
    match after {
        Some(c) => Ok(c
            .parse::<i64>()
            .map_err(|_| coded_error(codes::NOT_FOUND, "invalid cursor"))?
            + 1),
        None => Ok(0),
    }
}

/// Build a forward Relay connection from an already-mapped page. `start` is the
/// page's absolute offset; `has_more` came from the repo's `limit + 1` probe.
pub fn connection_from_page<T: OutputType>(
    nodes: Vec<T>,
    start: i64,
    has_more: bool,
) -> Connection<String, T, EmptyFields, EmptyFields> {
    let mut conn = Connection::new(start > 0, has_more);
    for (i, node) in nodes.into_iter().enumerate() {
        conn.edges
            .push(Edge::new((start + i as i64).to_string(), node));
    }
    conn
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_round_trips() {
        let id = encode_id("specimen_", "01ABC");
        assert_eq!(id.as_str(), "specimen_01ABC");
        assert_eq!(decode_id(&id, "specimen_").unwrap(), "01ABC");
        assert!(decode_id(&id, "locality_").is_err());
    }

    #[test]
    fn agent_id_accepts_person_or_group() {
        assert_eq!(decode_agent_id(&ID("person_01P".into())).unwrap(), "01P");
        assert_eq!(decode_agent_id(&ID("group_01G".into())).unwrap(), "01G");
        // An organization id is not an agent.
        assert!(decode_agent_id(&ID("organization_01O".into())).is_err());
        assert!(decode_agent_id(&ID("specimen_01S".into())).is_err());
    }

    #[test]
    fn offsets_and_limits() {
        assert_eq!(decode_offset(None).unwrap(), 0);
        assert_eq!(decode_offset(Some("4")).unwrap(), 5);
        assert!(decode_offset(Some("x")).is_err());
        assert_eq!(clamp_limit(None), 20);
        assert_eq!(clamp_limit(Some(500)), 100);
        assert_eq!(clamp_limit(Some(0)), 1);
    }

    #[test]
    fn connection_cursors_and_flags() {
        let conn = connection_from_page(vec!["a", "b"], 5, true);
        assert_eq!(conn.edges.len(), 2);
        assert_eq!(conn.edges[0].cursor, "5");
        assert_eq!(conn.edges[1].cursor, "6");
    }
}
