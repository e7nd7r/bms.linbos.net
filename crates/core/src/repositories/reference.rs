//! `:Reference` read repository (DES-004 §17). Fetch-by-id + a
//! filtered/paginated list (small curator-facing set, so it returns a `total`
//! count — DES-004 §3), plus the `cites` batch loader: the species a reference
//! cites, via the reverse of `(:Species)-[:CITED_IN]->(:Reference)`.

use std::collections::HashMap;

use anyhow::Result;
use neo4rs::{query, Graph, Query, Row};

use crate::domain::reference::Reference;
use crate::domain::taxon::Species;

use super::taxon::{row_to_species, SPECIES_FIELDS};

const RETURN_REFERENCE: &str = "RETURN r.referenceId AS referenceId, \
     r.referenceType AS referenceType, r.title AS title, \
     r.authorVerbatim AS authorVerbatim, r.editorVerbatim AS editorVerbatim, \
     r.year AS year, r.journalOrEditedBook AS journalOrEditedBook, \
     r.volume AS volume, r.pages AS pages, r.placePublished AS placePublished, \
     r.publisher AS publisher, r.url AS url, r.family AS family";

/// Filter for [`ReferenceRepo::list_page`]: title `contains` (case-insensitive),
/// exact `year`, `referenceType` `contains`. All criteria are ANDed.
#[derive(Default)]
pub struct ReferenceQuery {
    pub title_contains: Option<String>,
    pub year_eq: Option<String>,
    pub reference_type_contains: Option<String>,
}

impl ReferenceQuery {
    fn clauses(&self) -> Vec<&'static str> {
        let mut c = Vec::new();
        if self.title_contains.is_some() {
            c.push("toLower(r.title) CONTAINS toLower($title)");
        }
        if self.year_eq.is_some() {
            c.push("r.year = $year");
        }
        if self.reference_type_contains.is_some() {
            c.push("toLower(r.referenceType) CONTAINS toLower($rtype)");
        }
        c
    }

    fn bind(&self, mut q: Query) -> Query {
        if let Some(t) = &self.title_contains {
            q = q.param("title", t.as_str());
        }
        if let Some(y) = &self.year_eq {
            q = q.param("year", y.as_str());
        }
        if let Some(rt) = &self.reference_type_contains {
            q = q.param("rtype", rt.as_str());
        }
        q
    }
}

pub struct ReferenceRepo<'a> {
    graph: &'a Graph,
}

impl<'a> ReferenceRepo<'a> {
    pub fn new(graph: &'a Graph) -> Self {
        Self { graph }
    }

    pub async fn find_by_id(&self, reference_id: &str) -> Result<Option<Reference>> {
        let cypher = format!("MATCH (r:Reference {{referenceId: $id}}) {RETURN_REFERENCE}");
        let mut stream = self
            .graph
            .execute(query(&cypher).param("id", reference_id))
            .await?;
        Ok(match stream.next().await? {
            Some(row) => Some(row_to_reference(&row)?),
            None => None,
        })
    }

    /// One page (ordered by `year` desc then `referenceId`), plus the total
    /// count for the connection.
    pub async fn list_page(
        &self,
        q: &ReferenceQuery,
        limit: i64,
        offset: i64,
    ) -> Result<(Vec<Reference>, i64)> {
        let where_clause = if q.clauses().is_empty() {
            String::new()
        } else {
            format!("WHERE {}", q.clauses().join(" AND "))
        };
        let total = {
            let count = format!("MATCH (r:Reference) {where_clause} RETURN count(r) AS c");
            let mut stream = self.graph.execute(q.bind(query(&count))).await?;
            match stream.next().await? {
                Some(row) => row.get::<i64>("c")?,
                None => 0,
            }
        };
        let cypher = format!(
            "MATCH (r:Reference) {where_clause} \
             WITH r ORDER BY r.year DESC, r.referenceId ASC SKIP $skip LIMIT $limit {RETURN_REFERENCE}"
        );
        let built = q.bind(query(&cypher).param("skip", offset).param("limit", limit));
        let mut stream = self.graph.execute(built).await?;
        let mut refs = Vec::new();
        while let Some(row) = stream.next().await? {
            refs.push(row_to_reference(&row)?);
        }
        Ok((refs, total))
    }

    /// Batch-load the species each reference cites (the reverse of
    /// `(:Species)-[:CITED_IN]->(:Reference)`), grouped by `referenceId`.
    pub async fn cited_species_by_reference_ids(
        &self,
        reference_ids: &[String],
    ) -> Result<HashMap<String, Vec<Species>>> {
        let cypher = format!(
            "MATCH (t:Taxon:Species)-[:CITED_IN]->(r:Reference) WHERE r.referenceId IN $ids \
             RETURN r.referenceId AS sourceId, {SPECIES_FIELDS}"
        );
        let mut stream = self
            .graph
            .execute(query(&cypher).param("ids", reference_ids))
            .await?;
        let mut out: HashMap<String, Vec<Species>> = HashMap::new();
        while let Some(row) = stream.next().await? {
            let source_id: String = row.get("sourceId")?;
            out.entry(source_id)
                .or_default()
                .push(row_to_species(&row)?);
        }
        Ok(out)
    }
}

/// Map a `RETURN_REFERENCE` row to a [`Reference`], normalising the ETL's empty
/// strings (unpopulated legacy fields) to `None`.
fn row_to_reference(row: &Row) -> Result<Reference> {
    Ok(Reference {
        reference_id: row.get("referenceId")?,
        reference_type: blank_to_none(row.get("referenceType")?),
        title: blank_to_none(row.get("title")?),
        author_verbatim: blank_to_none(row.get("authorVerbatim")?),
        editor_verbatim: blank_to_none(row.get("editorVerbatim")?),
        year: blank_to_none(row.get("year")?),
        journal_or_edited_book: blank_to_none(row.get("journalOrEditedBook")?),
        volume: blank_to_none(row.get("volume")?),
        pages: blank_to_none(row.get("pages")?),
        place_published: blank_to_none(row.get("placePublished")?),
        publisher: blank_to_none(row.get("publisher")?),
        url: blank_to_none(row.get("url")?),
        family: blank_to_none(row.get("family")?),
    })
}

/// The ETL writes `""` for absent optional fields; treat those as `None`.
fn blank_to_none(v: Option<String>) -> Option<String> {
    v.filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_strings_become_none() {
        assert_eq!(blank_to_none(Some(String::new())), None);
        assert_eq!(blank_to_none(Some("x".into())), Some("x".into()));
        assert_eq!(blank_to_none(None), None);
    }
}
