//! `:Entomology:CollectionEvent` read repository (DES-004 §17). Fetch-by-id, a
//! paginated list, and a forward-edge batch loader for `locality` (`AT_LOCALITY`).

use std::collections::HashMap;

use anyhow::Result;
use bms_core::domain::people::Agent;
use bms_core::repositories::people::{agent_from_row, RETURN_AGENT_FIELDS};
use neo4rs::{query, Graph, Row};

use crate::domain::collection_event::CollectionEvent;
use crate::domain::locality::Locality;

use super::locality::row_to_locality;

const RETURN_COLLECTION_EVENT: &str = "RETURN c.collectionId AS collectionId, \
     c.collectionCode AS collectionCode, c.method AS method, c.site AS site, \
     toString(c.dateCollected) AS dateCollected, toString(c.xCoordinate) AS xCoordinate, \
     toString(c.yCoordinate) AS yCoordinate";

#[derive(Default)]
pub struct CollectionEventQuery {
    pub code_eq: Option<String>,
    /// Bare agent ULID (a `:Person` or `:Group`) — events this agent collected
    /// (`COLLECTED_BY`). Reverse access to the forward `collectedBy` edge.
    pub collected_by: Option<String>,
}

pub struct CollectionEventRepo<'a> {
    graph: &'a Graph,
}

impl<'a> CollectionEventRepo<'a> {
    pub fn new(graph: &'a Graph) -> Self {
        Self { graph }
    }

    pub async fn find_by_id(&self, collection_id: &str) -> Result<Option<CollectionEvent>> {
        let cypher =
            format!("MATCH (c:CollectionEvent {{collectionId: $id}}) {RETURN_COLLECTION_EVENT}");
        let mut stream = self
            .graph
            .execute(query(&cypher).param("id", collection_id))
            .await?;
        match stream.next().await? {
            Some(row) => Ok(Some(row_to_collection_event(&row)?)),
            None => Ok(None),
        }
    }

    /// One page (ordered by `collectionCode`/`collectionId`); `has_more` via the
    /// `limit + 1` probe (no count — DES-004 §3).
    pub async fn list_page(
        &self,
        q: &CollectionEventQuery,
        limit: i64,
        offset: i64,
    ) -> Result<(Vec<CollectionEvent>, bool)> {
        let mut match_clause = String::from("MATCH (c:CollectionEvent)");
        let mut clauses = Vec::new();
        if q.collected_by.is_some() {
            // Agent ULIDs are globally unique, so an id matches at most one of
            // the person/group id properties.
            match_clause.push_str(" MATCH (c)-[:COLLECTED_BY]->(ca:Agent)");
            clauses.push("(ca.personId = $collectedBy OR ca.groupId = $collectedBy)");
        }
        if q.code_eq.is_some() {
            clauses.push("c.collectionCode = $code");
        }
        let where_clause = if clauses.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", clauses.join(" AND "))
        };
        let cypher = format!(
            "{match_clause} {where_clause} \
             WITH c ORDER BY c.collectionCode ASC, c.collectionId ASC SKIP $skip LIMIT $lim \
             {RETURN_COLLECTION_EVENT}"
        );
        let mut q_built = query(&cypher).param("skip", offset).param("lim", limit + 1);
        if let Some(c) = &q.code_eq {
            q_built = q_built.param("code", c.as_str());
        }
        if let Some(a) = &q.collected_by {
            q_built = q_built.param("collectedBy", a.as_str());
        }
        let mut stream = self.graph.execute(q_built).await?;
        let mut events = Vec::new();
        while let Some(row) = stream.next().await? {
            events.push(row_to_collection_event(&row)?);
        }
        let has_more = events.len() as i64 > limit;
        events.truncate(limit as usize);
        Ok((events, has_more))
    }

    /// Forward loader — each collection event's locality (`AT_LOCALITY`).
    pub async fn localities_by_collection_event_ids(
        &self,
        ids: &[String],
    ) -> Result<HashMap<String, Locality>> {
        let cypher = "MATCH (c:CollectionEvent)-[:AT_LOCALITY]->(l:Locality) \
             WHERE c.collectionId IN $ids \
             RETURN c.collectionId AS collectionId, l.localityId AS localityId, \
                    l.localityCode AS localityCode, l.name AS name, l.country AS country, \
                    l.stateProvince AS stateProvince, l.district AS district, \
                    toString(l.latitude) AS latitude, toString(l.longitude) AS longitude, \
                    toString(l.elevation) AS elevation";
        let mut stream = self.graph.execute(query(cypher).param("ids", ids)).await?;
        let mut out = HashMap::new();
        while let Some(row) = stream.next().await? {
            let collection_id: String = row.get("collectionId")?;
            out.insert(collection_id, row_to_locality(&row)?);
        }
        Ok(out)
    }

    /// Forward loader — each event's collectors (`COLLECTED_BY` → `:Agent`),
    /// grouped by `collectionId`. An agent is a `:Person` or `:Group`.
    pub async fn collected_by_by_collection_event_ids(
        &self,
        ids: &[String],
    ) -> Result<HashMap<String, Vec<Agent>>> {
        let cypher = format!(
            "MATCH (c:CollectionEvent)-[:COLLECTED_BY]->(a:Agent) WHERE c.collectionId IN $ids \
             RETURN c.collectionId AS sourceId, {RETURN_AGENT_FIELDS}"
        );
        let mut stream = self.graph.execute(query(&cypher).param("ids", ids)).await?;
        let mut out: HashMap<String, Vec<Agent>> = HashMap::new();
        while let Some(row) = stream.next().await? {
            let source_id: String = row.get("sourceId")?;
            out.entry(source_id)
                .or_default()
                .push(agent_from_row(&row)?);
        }
        Ok(out)
    }
}

/// Map a `RETURN_COLLECTION_EVENT` row (or a join projecting the same aliases)
/// to a [`CollectionEvent`]. Shared with the specimen loader.
pub(crate) fn row_to_collection_event(row: &Row) -> Result<CollectionEvent> {
    Ok(CollectionEvent {
        collection_id: row.get("collectionId")?,
        collection_code: row.get("collectionCode")?,
        method: row.get("method")?,
        site: row.get("site")?,
        date_collected: row.get("dateCollected")?,
        x_coordinate: row.get("xCoordinate")?,
        y_coordinate: row.get("yCoordinate")?,
    })
}
