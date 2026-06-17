//! `:Entomology:Locality` read repository (DES-004 §17). Fetch-by-id + a
//! paginated list. Leaf entity (no outgoing edges in v1).

use anyhow::Result;
use neo4rs::{query, Graph, Row};

use crate::domain::locality::Locality;

const RETURN_LOCALITY: &str = "RETURN l.localityId AS localityId, l.localityCode AS localityCode, \
     l.name AS name, l.country AS country, l.stateProvince AS stateProvince, \
     l.district AS district, toString(l.latitude) AS latitude, \
     toString(l.longitude) AS longitude, toString(l.elevation) AS elevation";

#[derive(Default)]
pub struct LocalityQuery {
    pub code_eq: Option<String>,
    pub name_contains: Option<String>,
    pub country_eq: Option<String>,
}

pub struct LocalityRepo<'a> {
    graph: &'a Graph,
}

impl<'a> LocalityRepo<'a> {
    pub fn new(graph: &'a Graph) -> Self {
        Self { graph }
    }

    pub async fn find_by_id(&self, locality_id: &str) -> Result<Option<Locality>> {
        let cypher = format!("MATCH (l:Locality {{localityId: $id}}) {RETURN_LOCALITY}");
        let mut stream = self
            .graph
            .execute(query(&cypher).param("id", locality_id))
            .await?;
        match stream.next().await? {
            Some(row) => Ok(Some(row_to_locality(&row)?)),
            None => Ok(None),
        }
    }

    /// One page (ordered by `localityCode`/`localityId`); `has_more` via the
    /// `limit + 1` probe.
    pub async fn list_page(
        &self,
        q: &LocalityQuery,
        limit: i64,
        offset: i64,
    ) -> Result<(Vec<Locality>, bool)> {
        let mut clauses = Vec::new();
        if q.code_eq.is_some() {
            clauses.push("l.localityCode = $code");
        }
        if q.name_contains.is_some() {
            clauses.push("toLower(l.name) CONTAINS toLower($name)");
        }
        if q.country_eq.is_some() {
            clauses.push("l.country = $country");
        }
        let where_clause = if clauses.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", clauses.join(" AND "))
        };
        let cypher = format!(
            "MATCH (l:Locality) {where_clause} \
             WITH l ORDER BY l.localityCode ASC, l.localityId ASC SKIP $skip LIMIT $lim \
             {RETURN_LOCALITY}"
        );
        let mut q_built = query(&cypher).param("skip", offset).param("lim", limit + 1);
        if let Some(c) = &q.code_eq {
            q_built = q_built.param("code", c.as_str());
        }
        if let Some(n) = &q.name_contains {
            q_built = q_built.param("name", n.as_str());
        }
        if let Some(c) = &q.country_eq {
            q_built = q_built.param("country", c.as_str());
        }
        let mut stream = self.graph.execute(q_built).await?;
        let mut localities = Vec::new();
        while let Some(row) = stream.next().await? {
            localities.push(row_to_locality(&row)?);
        }
        let has_more = localities.len() as i64 > limit;
        localities.truncate(limit as usize);
        Ok((localities, has_more))
    }
}

/// Map a `RETURN_LOCALITY` row (or a join projecting the same aliases) to a
/// [`Locality`]. Shared with the collection-event loader.
pub(crate) fn row_to_locality(row: &Row) -> Result<Locality> {
    Ok(Locality {
        locality_id: row.get("localityId")?,
        locality_code: row.get("localityCode")?,
        name: row.get("name")?,
        country: row.get("country")?,
        state_province: row.get("stateProvince")?,
        district: row.get("district")?,
        latitude: row.get("latitude")?,
        longitude: row.get("longitude")?,
        elevation: row.get("elevation")?,
    })
}
