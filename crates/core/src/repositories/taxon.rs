//! `:Taxon:Species` read repository (DES-004 §17). Read-only browse path for
//! F3-01: fetch-by-id, a filtered/paginated species list, and batch loaders for
//! the `images` / `determinations` connections (one Cypher per edge per request
//! — DES-004 §8 N+1 mitigation).
//!
//! Datetimes/dates are read as strings via `toString(...)` (as in the user
//! repo), sidestepping driver temporal types.

use std::collections::HashMap;

use anyhow::{Context as _, Result};
use neo4rs::{query, Graph, Row};

use crate::domain::determination::Determination;
use crate::domain::media::Image;
use crate::domain::people::Agent;
use crate::domain::taxon::{Species, TaxonRank, TaxonomicStatus};
use crate::repositories::people::{agent_from_row, RETURN_AGENT_FIELDS};

/// Species projection fields, bound to alias `t`, without the `RETURN` keyword
/// so sibling repositories can embed it in a join projection (e.g. the citation
/// loader). [`row_to_species`] maps a row carrying these aliases.
pub(crate) const SPECIES_FIELDS: &str = "t.taxonId AS taxonId, t.taxonCode AS taxonCode, \
     t.scientificName AS scientificName, t.canonicalName AS canonicalName, \
     t.nameAuthorship AS authorship, t.rank AS rank, t.status AS status";

/// Filter for [`SpeciesRepo::list_page`]. All criteria are ANDed; `None` skips
/// the clause. Case-insensitive name match (DES-004 §4); exact code match.
#[derive(Default)]
pub struct SpeciesQuery {
    /// Case-insensitive substring match on `scientificName`.
    pub name_contains: Option<String>,
    /// Exact `taxonCode` match.
    pub code_eq: Option<String>,
    /// Stored status string (`"accepted"` / `"synonym"`).
    pub status_eq: Option<String>,
}

pub struct SpeciesRepo<'a> {
    graph: &'a Graph,
}

impl<'a> SpeciesRepo<'a> {
    pub fn new(graph: &'a Graph) -> Self {
        Self { graph }
    }

    /// Fetch one species by its bare ULID. `None` if no `:Species` has it.
    pub async fn find_by_id(&self, taxon_id: &str) -> Result<Option<Species>> {
        let cypher = format!("MATCH (t:Taxon:Species {{taxonId: $id}}) RETURN {SPECIES_FIELDS}");
        let mut stream = self
            .graph
            .execute(query(&cypher).param("id", taxon_id))
            .await?;
        match stream.next().await? {
            Some(row) => Ok(Some(row_to_species(&row)?)),
            None => Ok(None),
        }
    }

    /// One page of species, ordered by `scientificName` then `taxonId` (stable
    /// for cursoring), plus the total matching count for the connection.
    pub async fn list_page(
        &self,
        q: &SpeciesQuery,
        limit: i64,
        offset: i64,
    ) -> Result<(Vec<Species>, i64)> {
        let (where_clause, binder) = q.cypher_where();

        let count_cypher = format!("MATCH (t:Taxon:Species) {where_clause} RETURN count(t) AS c");
        let total = {
            let mut stream = self.graph.execute(binder(query(&count_cypher))).await?;
            match stream.next().await? {
                Some(row) => row.get::<i64>("c")?,
                None => 0,
            }
        };

        let page_cypher = format!(
            "MATCH (t:Taxon:Species) {where_clause} \
             WITH t ORDER BY t.scientificName ASC, t.taxonId ASC SKIP $skip LIMIT $limit \
             RETURN {SPECIES_FIELDS}"
        );
        let mut stream = self
            .graph
            .execute(
                binder(query(&page_cypher))
                    .param("skip", offset)
                    .param("limit", limit),
            )
            .await?;
        let mut species = Vec::new();
        while let Some(row) = stream.next().await? {
            species.push(row_to_species(&row)?);
        }
        Ok((species, total))
    }

    /// Batch-load images for a set of taxa (`:Image-[:DEPICTED_IN]->:Taxon`),
    /// grouped by `taxonId`. Backs `ImagesByTaxonIdLoader` (DES-004 §8).
    pub async fn images_by_taxon_ids(
        &self,
        taxon_ids: &[String],
    ) -> Result<HashMap<String, Vec<Image>>> {
        let cypher = "MATCH (i:Image)-[:DEPICTED_IN]->(t:Taxon) WHERE t.taxonId IN $ids \
             RETURN t.taxonId AS taxonId, i.mediaId AS mediaId, i.mime AS mime, \
                    i.bytes AS bytes, i.caption AS caption";
        let mut stream = self
            .graph
            .execute(query(cypher).param("ids", taxon_ids))
            .await?;
        let mut out: HashMap<String, Vec<Image>> = HashMap::new();
        while let Some(row) = stream.next().await? {
            let taxon_id: String = row.get("taxonId")?;
            out.entry(taxon_id).or_default().push(Image {
                media_id: row.get("mediaId")?,
                mime: row.get("mime")?,
                bytes: row.get("bytes")?,
                notes: row.get("caption")?,
            });
        }
        Ok(out)
    }

    /// Batch-load determinations for a set of taxa
    /// (`:Determination-[:OF_TAXON]->:Taxon`), grouped by `taxonId`.
    pub async fn determinations_by_taxon_ids(
        &self,
        taxon_ids: &[String],
    ) -> Result<HashMap<String, Vec<Determination>>> {
        let cypher = "MATCH (d:Determination)-[:OF_TAXON]->(t:Taxon) WHERE t.taxonId IN $ids \
             RETURN t.taxonId AS taxonId, d.determinationId AS determinationId, \
                    toString(d.date) AS date, coalesce(d.current, false) AS current";
        let mut stream = self
            .graph
            .execute(query(cypher).param("ids", taxon_ids))
            .await?;
        let mut out: HashMap<String, Vec<Determination>> = HashMap::new();
        while let Some(row) = stream.next().await? {
            let taxon_id: String = row.get("taxonId")?;
            out.entry(taxon_id).or_default().push(Determination {
                determination_id: row.get("determinationId")?,
                date: row.get("date")?,
                current: row.get("current")?,
            });
        }
        Ok(out)
    }

    /// Batch-load each determination's determiner agent
    /// (`:Determination-[:DETERMINED_BY]->:Agent`), keyed by `determinationId`.
    /// A determination records a single identification, so one agent per key.
    pub async fn determiners_by_determination_ids(
        &self,
        determination_ids: &[String],
    ) -> Result<HashMap<String, Agent>> {
        let cypher = format!(
            "MATCH (d:Determination)-[:DETERMINED_BY]->(a:Agent) \
             WHERE d.determinationId IN $ids \
             RETURN d.determinationId AS sourceId, {RETURN_AGENT_FIELDS}"
        );
        let mut stream = self
            .graph
            .execute(query(&cypher).param("ids", determination_ids))
            .await?;
        let mut out = HashMap::new();
        while let Some(row) = stream.next().await? {
            let source_id: String = row.get("sourceId")?;
            out.insert(source_id, agent_from_row(&row)?);
        }
        Ok(out)
    }
}

impl SpeciesQuery {
    /// Build the `WHERE` clause + a closure that binds the matching params onto
    /// a query. Returns an empty clause when no criteria are set. Kept pure +
    /// owned so it can be reused for both the count and page queries.
    fn cypher_where(&self) -> (String, impl Fn(neo4rs::Query) -> neo4rs::Query + '_) {
        let mut clauses = Vec::new();
        if self.name_contains.is_some() {
            clauses.push("toLower(t.scientificName) CONTAINS toLower($name)");
        }
        if self.code_eq.is_some() {
            clauses.push("t.taxonCode = $code");
        }
        if self.status_eq.is_some() {
            clauses.push("t.status = $status");
        }
        let where_clause = if clauses.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", clauses.join(" AND "))
        };

        let binder = move |mut q: neo4rs::Query| {
            if let Some(name) = &self.name_contains {
                q = q.param("name", name.as_str());
            }
            if let Some(code) = &self.code_eq {
                q = q.param("code", code.as_str());
            }
            if let Some(status) = &self.status_eq {
                q = q.param("status", status.as_str());
            }
            q
        };
        (where_clause, binder)
    }
}

/// Map a row carrying the [`SPECIES_FIELDS`] aliases to a [`Species`]. Shared
/// with sibling repos (the citation loader).
pub(crate) fn row_to_species(row: &Row) -> Result<Species> {
    let rank_s: String = row.get("rank")?;
    let status_s: String = row.get("status")?;
    Ok(Species {
        taxon_id: row.get("taxonId")?,
        taxon_code: row.get("taxonCode")?,
        scientific_name: row.get("scientificName")?,
        canonical_name: row.get("canonicalName")?,
        authorship: row.get("authorship")?,
        rank: TaxonRank::from_stored(&rank_s)
            .with_context(|| format!("bad stored rank {rank_s:?}"))?,
        status: TaxonomicStatus::from_stored(&status_s)
            .with_context(|| format!("bad stored status {status_s:?}"))?,
    })
}
