//! `:Entomology:Specimen` read repository (DES-004 §17). Fetch-by-id, a
//! filtered/paginated list (incl. the `inTaxon` reverse-access filter that
//! replaces the unbuildable `Species.entomology` nesting), and forward-edge
//! batch loaders for `species` (via the current determination) and
//! `collectionEvent` (DES-004 §8).
//!
//! Large lists (≈20k specimens) skip a `count(*)` (DES-004 §3) — the page query
//! fetches `limit + 1` rows and reports `has_more` instead.

use std::collections::HashMap;

use anyhow::{Context as _, Result};
use bms_core::domain::people::{Agent, Organization};
use bms_core::domain::taxon::{Species, TaxonRank, TaxonomicStatus};
use bms_core::repositories::people::{agent_from_row, RETURN_AGENT_FIELDS};
use neo4rs::{query, Graph, Row};

use crate::domain::collection_event::CollectionEvent;
use crate::domain::specimen::Specimen;

use super::collection_event::row_to_collection_event;

const RETURN_SPECIMEN: &str = "RETURN s.specimenId AS specimenId, s.specimenCode AS specimenCode, \
     s.typeStatus AS typeStatus, s.stageSex AS stageSex, s.storage AS storage, \
     s.abundance AS abundance, s.medium AS medium, toString(s.datePrepared) AS datePrepared";

/// Filter for [`SpecimenRepo::list_page`] (F3-02 subset).
#[derive(Default)]
pub struct SpecimenQuery {
    /// Exact `specimenCode`.
    pub code_eq: Option<String>,
    /// Case-insensitive substring on `typeStatus`.
    pub type_status_contains: Option<String>,
    /// Bare taxon ULID — specimens whose **current** determination is that
    /// taxon. The first-class replacement for `species { entomology { specimens } }`.
    pub in_taxon: Option<String>,
    /// Bare agent ULID (a `:Person` or `:Group`) — specimens this agent
    /// prepared (`PREPARED_BY`). Reverse access to the forward `preparedBy` edge.
    pub prepared_by: Option<String>,
    /// Bare organization ULID — specimens deposited at that institution
    /// (`DEPOSITED_AT`). Reverse access to the forward `depositedAt` edge.
    pub deposited_at: Option<String>,
}

pub struct SpecimenRepo<'a> {
    graph: &'a Graph,
}

impl<'a> SpecimenRepo<'a> {
    pub fn new(graph: &'a Graph) -> Self {
        Self { graph }
    }

    pub async fn find_by_id(&self, specimen_id: &str) -> Result<Option<Specimen>> {
        let cypher = format!("MATCH (s:Specimen {{specimenId: $id}}) {RETURN_SPECIMEN}");
        let mut stream = self
            .graph
            .execute(query(&cypher).param("id", specimen_id))
            .await?;
        match stream.next().await? {
            Some(row) => Ok(Some(row_to_specimen(&row)?)),
            None => Ok(None),
        }
    }

    /// One page (ordered by `specimenCode`/`specimenId`). Returns the page plus
    /// `has_more` (computed via the `limit + 1` probe — no count on this big set).
    pub async fn list_page(
        &self,
        q: &SpecimenQuery,
        limit: i64,
        offset: i64,
    ) -> Result<(Vec<Specimen>, bool)> {
        let mut match_clause = String::from("MATCH (s:Specimen)");
        if q.in_taxon.is_some() {
            match_clause.push_str(
                " MATCH (s)-[:HAS_DETERMINATION]->(:Determination {current: true})\
                  -[:OF_TAXON]->(:Taxon {taxonId: $taxonId})",
            );
        }
        if q.deposited_at.is_some() {
            match_clause
                .push_str(" MATCH (s)-[:DEPOSITED_AT]->(:Organization {orgId: $depositedAt})");
        }
        let mut clauses = Vec::new();
        if q.prepared_by.is_some() {
            // Agent ULIDs are globally unique, so an id matches at most one of
            // the person/group id properties.
            match_clause.push_str(" MATCH (s)-[:PREPARED_BY]->(pa:Agent)");
            clauses.push("(pa.personId = $preparedBy OR pa.groupId = $preparedBy)");
        }
        if q.code_eq.is_some() {
            clauses.push("s.specimenCode = $code");
        }
        if q.type_status_contains.is_some() {
            clauses.push("toLower(s.typeStatus) CONTAINS toLower($ts)");
        }
        let where_clause = if clauses.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", clauses.join(" AND "))
        };

        let cypher = format!(
            "{match_clause} {where_clause} \
             WITH s ORDER BY s.specimenCode ASC, s.specimenId ASC SKIP $skip LIMIT $lim \
             {RETURN_SPECIMEN}"
        );
        let mut q_built = query(&cypher).param("skip", offset).param("lim", limit + 1);
        if let Some(t) = &q.in_taxon {
            q_built = q_built.param("taxonId", t.as_str());
        }
        if let Some(a) = &q.prepared_by {
            q_built = q_built.param("preparedBy", a.as_str());
        }
        if let Some(o) = &q.deposited_at {
            q_built = q_built.param("depositedAt", o.as_str());
        }
        if let Some(c) = &q.code_eq {
            q_built = q_built.param("code", c.as_str());
        }
        if let Some(ts) = &q.type_status_contains {
            q_built = q_built.param("ts", ts.as_str());
        }

        let mut stream = self.graph.execute(q_built).await?;
        let mut specimens = Vec::new();
        while let Some(row) = stream.next().await? {
            specimens.push(row_to_specimen(&row)?);
        }
        let has_more = specimens.len() as i64 > limit;
        specimens.truncate(limit as usize);
        Ok((specimens, has_more))
    }

    /// Forward loader — each specimen's collection event (`FROM_COLLECTION`).
    pub async fn collection_events_by_specimen_ids(
        &self,
        ids: &[String],
    ) -> Result<HashMap<String, CollectionEvent>> {
        let cypher = "MATCH (s:Specimen)-[:FROM_COLLECTION]->(c:CollectionEvent) \
             WHERE s.specimenId IN $ids \
             RETURN s.specimenId AS specimenId, c.collectionId AS collectionId, \
                    c.collectionCode AS collectionCode, c.method AS method, c.site AS site, \
                    toString(c.dateCollected) AS dateCollected, \
                    toString(c.xCoordinate) AS xCoordinate, toString(c.yCoordinate) AS yCoordinate";
        let mut stream = self.graph.execute(query(cypher).param("ids", ids)).await?;
        let mut out = HashMap::new();
        while let Some(row) = stream.next().await? {
            let specimen_id: String = row.get("specimenId")?;
            out.insert(specimen_id, row_to_collection_event(&row)?);
        }
        Ok(out)
    }

    /// Forward loader — each specimen's preparers (`PREPARED_BY` → `:Agent`),
    /// grouped by `specimenId`. An agent is a `:Person` or `:Group`.
    pub async fn prepared_by_by_specimen_ids(
        &self,
        ids: &[String],
    ) -> Result<HashMap<String, Vec<Agent>>> {
        let cypher = format!(
            "MATCH (s:Specimen)-[:PREPARED_BY]->(a:Agent) WHERE s.specimenId IN $ids \
             RETURN s.specimenId AS sourceId, {RETURN_AGENT_FIELDS}"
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

    /// Forward loader — each specimen's depositing institution (`DEPOSITED_AT`
    /// → `:Organization`), keyed by `specimenId` (a specimen is held at one).
    pub async fn deposited_at_by_specimen_ids(
        &self,
        ids: &[String],
    ) -> Result<HashMap<String, Organization>> {
        let cypher = "MATCH (s:Specimen)-[:DEPOSITED_AT]->(o:Organization) \
             WHERE s.specimenId IN $ids \
             RETURN s.specimenId AS specimenId, o.orgId AS orgId, \
                    o.organizationCode AS organizationCode, o.name AS name, o.country AS country";
        let mut stream = self.graph.execute(query(cypher).param("ids", ids)).await?;
        let mut out = HashMap::new();
        while let Some(row) = stream.next().await? {
            let specimen_id: String = row.get("specimenId")?;
            out.insert(
                specimen_id,
                Organization {
                    org_id: row.get("orgId")?,
                    organization_code: row.get("organizationCode")?,
                    name: row.get("name")?,
                    country: row.get("country")?,
                },
            );
        }
        Ok(out)
    }

    /// Forward loader — each specimen's determined taxon, via its **current**
    /// determination. Returned as a core `Species` (the determined taxon may be
    /// a higher rank; the projection handles any rank).
    pub async fn species_by_specimen_ids(
        &self,
        ids: &[String],
    ) -> Result<HashMap<String, Species>> {
        let cypher = "MATCH (s:Specimen)-[:HAS_DETERMINATION]->(:Determination {current: true})\
                      -[:OF_TAXON]->(t:Taxon) \
             WHERE s.specimenId IN $ids \
             RETURN s.specimenId AS specimenId, t.taxonId AS taxonId, t.taxonCode AS taxonCode, \
                    t.scientificName AS scientificName, t.canonicalName AS canonicalName, \
                    t.nameAuthorship AS authorship, t.rank AS rank, t.status AS status";
        let mut stream = self.graph.execute(query(cypher).param("ids", ids)).await?;
        let mut out = HashMap::new();
        while let Some(row) = stream.next().await? {
            let specimen_id: String = row.get("specimenId")?;
            out.insert(specimen_id, row_to_species(&row)?);
        }
        Ok(out)
    }
}

fn row_to_specimen(row: &Row) -> Result<Specimen> {
    Ok(Specimen {
        specimen_id: row.get("specimenId")?,
        specimen_code: row.get("specimenCode")?,
        type_status: row.get("typeStatus")?,
        stage_sex: row.get("stageSex")?,
        storage: row.get("storage")?,
        abundance: row.get("abundance")?,
        medium: row.get("medium")?,
        date_prepared: row.get("datePrepared")?,
    })
}

/// Map a taxon projection (aliased as above) to a core [`Species`]. Shared with
/// the species loader; mirrors `bms-core`'s own row mapper.
fn row_to_species(row: &Row) -> Result<Species> {
    let rank_s: String = row.get("rank")?;
    let status_s: String = row.get("status")?;
    Ok(Species {
        taxon_id: row.get("taxonId")?,
        taxon_code: row.get("taxonCode")?,
        scientific_name: row.get("scientificName")?,
        canonical_name: row.get("canonicalName")?,
        authorship: row.get("authorship")?,
        rank: TaxonRank::from_stored(&rank_s).with_context(|| format!("bad rank {rank_s:?}"))?,
        status: TaxonomicStatus::from_stored(&status_s)
            .with_context(|| format!("bad status {status_s:?}"))?,
    })
}
