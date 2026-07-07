//! People & organisation read repositories (DES-004 §17). Fetch-by-id + a
//! filtered/paginated list per entity. Small curator-facing sets, so each list
//! returns a `total` count (DES-004 §3), ordered by the researcher code.

use anyhow::{Context as _, Result};
use neo4rs::{query, Graph, Query, Row, Txn};

use crate::domain::people::{Agent, Group, Organization, Person};

const RETURN_PERSON: &str = "RETURN p.personId AS personId, p.personCode AS personCode, \
     coalesce(p.fullName, p.personCode) AS displayName, p.firstName AS firstName, \
     p.lastName AS lastName, p.email AS email, p.country AS country";

const RETURN_GROUP: &str = "RETURN g.groupId AS groupId, g.groupCode AS groupCode, \
     coalesce(g.name, g.groupCode) AS displayName";

const RETURN_ORG: &str = "RETURN o.orgId AS orgId, o.organizationCode AS organizationCode, \
     o.name AS name, o.country AS country";

fn where_of(clauses: &[&str]) -> String {
    if clauses.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", clauses.join(" AND "))
    }
}

/// Cypher projection of an `:Agent` node (Person|Group), to be `RETURN`ed by any
/// query that resolves an agent edge. The agent node must be bound as `a`; the
/// caller prepends its own source-key column (e.g. `RETURN s.specimenId AS
/// sourceId, {RETURN_AGENT_FIELDS}`). Map rows with [`agent_from_row`].
pub const RETURN_AGENT_FIELDS: &str = "('Person' IN labels(a)) AS isPerson, \
     a.personId AS personId, a.personCode AS personCode, \
     a.groupId AS groupId, a.groupCode AS groupCode, \
     coalesce(a.fullName, a.name, a.personCode, a.groupCode) AS agentDisplay, \
     a.firstName AS firstName, a.lastName AS lastName, a.email AS email, a.country AS country";

/// Map a row projected via [`RETURN_AGENT_FIELDS`] to a domain [`Agent`]. The
/// `isPerson` label discriminator selects the variant, so only that variant's
/// (non-null) id/code columns are read.
pub fn agent_from_row(row: &Row) -> Result<Agent> {
    if row.get::<bool>("isPerson")? {
        Ok(Agent::Person(Person {
            person_id: row.get("personId")?,
            person_code: row.get("personCode")?,
            display_name: row.get("agentDisplay")?,
            first_name: row.get("firstName")?,
            last_name: row.get("lastName")?,
            email: row.get("email")?,
            country: row.get("country")?,
        }))
    } else {
        Ok(Agent::Group(Group {
            group_id: row.get("groupId")?,
            group_code: row.get("groupCode")?,
            display_name: row.get("agentDisplay")?,
        }))
    }
}

// --- Person ---------------------------------------------------------------

/// Filter for [`PersonRepo::list_page`]: name `contains` (case-insensitive, on
/// `displayName`), exact `code`, exact `country`.
#[derive(Default)]
pub struct PersonQuery {
    pub name_contains: Option<String>,
    pub code_eq: Option<String>,
    pub country_eq: Option<String>,
}

impl PersonQuery {
    fn clauses(&self) -> Vec<&'static str> {
        let mut c = Vec::new();
        if self.name_contains.is_some() {
            c.push("toLower(coalesce(p.fullName, p.personCode)) CONTAINS toLower($name)");
        }
        if self.code_eq.is_some() {
            c.push("p.personCode = $code");
        }
        if self.country_eq.is_some() {
            c.push("p.country = $country");
        }
        c
    }

    fn bind(&self, mut q: Query) -> Query {
        if let Some(n) = &self.name_contains {
            q = q.param("name", n.as_str());
        }
        if let Some(c) = &self.code_eq {
            q = q.param("code", c.as_str());
        }
        if let Some(c) = &self.country_eq {
            q = q.param("country", c.as_str());
        }
        q
    }
}

pub struct PersonRepo<'a> {
    graph: &'a Graph,
}

impl<'a> PersonRepo<'a> {
    pub fn new(graph: &'a Graph) -> Self {
        Self { graph }
    }

    pub async fn find_by_id(&self, person_id: &str) -> Result<Option<Person>> {
        let cypher = format!("MATCH (p:Person {{personId: $id}}) {RETURN_PERSON}");
        let mut stream = self
            .graph
            .execute(query(&cypher).param("id", person_id))
            .await?;
        Ok(match stream.next().await? {
            Some(row) => Some(row_to_person(&row)?),
            None => None,
        })
    }

    pub async fn list_page(
        &self,
        q: &PersonQuery,
        limit: i64,
        offset: i64,
    ) -> Result<(Vec<Person>, i64)> {
        let where_clause = where_of(&q.clauses());
        let total = scalar(
            self.graph,
            q.bind(query(&format!(
                "MATCH (p:Person) {where_clause} RETURN count(p) AS c"
            ))),
        )
        .await?;
        let cypher = format!(
            "MATCH (p:Person) {where_clause} \
             WITH p ORDER BY p.personCode ASC, p.personId ASC SKIP $skip LIMIT $limit {RETURN_PERSON}"
        );
        let built = q.bind(query(&cypher).param("skip", offset).param("limit", limit));
        let mut stream = self.graph.execute(built).await?;
        let mut people = Vec::new();
        while let Some(row) = stream.next().await? {
            people.push(row_to_person(&row)?);
        }
        Ok((people, total))
    }
}

// --- Group ----------------------------------------------------------------

/// Filter for [`GroupRepo::list_page`]: name `contains`, exact `code`.
#[derive(Default)]
pub struct GroupQuery {
    pub name_contains: Option<String>,
    pub code_eq: Option<String>,
}

impl GroupQuery {
    fn clauses(&self) -> Vec<&'static str> {
        let mut c = Vec::new();
        if self.name_contains.is_some() {
            c.push("toLower(coalesce(g.name, g.groupCode)) CONTAINS toLower($name)");
        }
        if self.code_eq.is_some() {
            c.push("g.groupCode = $code");
        }
        c
    }

    fn bind(&self, mut q: Query) -> Query {
        if let Some(n) = &self.name_contains {
            q = q.param("name", n.as_str());
        }
        if let Some(c) = &self.code_eq {
            q = q.param("code", c.as_str());
        }
        q
    }
}

pub struct GroupRepo<'a> {
    graph: &'a Graph,
}

impl<'a> GroupRepo<'a> {
    pub fn new(graph: &'a Graph) -> Self {
        Self { graph }
    }

    pub async fn find_by_id(&self, group_id: &str) -> Result<Option<Group>> {
        let cypher = format!("MATCH (g:Group {{groupId: $id}}) {RETURN_GROUP}");
        let mut stream = self
            .graph
            .execute(query(&cypher).param("id", group_id))
            .await?;
        Ok(match stream.next().await? {
            Some(row) => Some(row_to_group(&row)?),
            None => None,
        })
    }

    pub async fn list_page(
        &self,
        q: &GroupQuery,
        limit: i64,
        offset: i64,
    ) -> Result<(Vec<Group>, i64)> {
        let where_clause = where_of(&q.clauses());
        let total = scalar(
            self.graph,
            q.bind(query(&format!(
                "MATCH (g:Group) {where_clause} RETURN count(g) AS c"
            ))),
        )
        .await?;
        let cypher = format!(
            "MATCH (g:Group) {where_clause} \
             WITH g ORDER BY g.groupCode ASC, g.groupId ASC SKIP $skip LIMIT $limit {RETURN_GROUP}"
        );
        let built = q.bind(query(&cypher).param("skip", offset).param("limit", limit));
        let mut stream = self.graph.execute(built).await?;
        let mut groups = Vec::new();
        while let Some(row) = stream.next().await? {
            groups.push(row_to_group(&row)?);
        }
        Ok((groups, total))
    }
}

// --- Organization ---------------------------------------------------------

/// Filter for [`OrganizationRepo::list_page`]: name `contains`, exact `code`,
/// exact `country`.
#[derive(Default)]
pub struct OrganizationQuery {
    pub name_contains: Option<String>,
    pub code_eq: Option<String>,
    pub country_eq: Option<String>,
}

impl OrganizationQuery {
    fn clauses(&self) -> Vec<&'static str> {
        let mut c = Vec::new();
        if self.name_contains.is_some() {
            c.push("toLower(o.name) CONTAINS toLower($name)");
        }
        if self.code_eq.is_some() {
            c.push("o.organizationCode = $code");
        }
        if self.country_eq.is_some() {
            c.push("o.country = $country");
        }
        c
    }

    fn bind(&self, mut q: Query) -> Query {
        if let Some(n) = &self.name_contains {
            q = q.param("name", n.as_str());
        }
        if let Some(c) = &self.code_eq {
            q = q.param("code", c.as_str());
        }
        if let Some(c) = &self.country_eq {
            q = q.param("country", c.as_str());
        }
        q
    }
}

pub struct OrganizationRepo<'a> {
    graph: &'a Graph,
}

impl<'a> OrganizationRepo<'a> {
    pub fn new(graph: &'a Graph) -> Self {
        Self { graph }
    }

    pub async fn find_by_id(&self, org_id: &str) -> Result<Option<Organization>> {
        let cypher = format!("MATCH (o:Organization {{orgId: $id}}) {RETURN_ORG}");
        let mut stream = self
            .graph
            .execute(query(&cypher).param("id", org_id))
            .await?;
        Ok(match stream.next().await? {
            Some(row) => Some(row_to_org(&row)?),
            None => None,
        })
    }

    pub async fn list_page(
        &self,
        q: &OrganizationQuery,
        limit: i64,
        offset: i64,
    ) -> Result<(Vec<Organization>, i64)> {
        let where_clause = where_of(&q.clauses());
        let total = scalar(
            self.graph,
            q.bind(query(&format!(
                "MATCH (o:Organization) {where_clause} RETURN count(o) AS c"
            ))),
        )
        .await?;
        let cypher = format!(
            "MATCH (o:Organization) {where_clause} \
             WITH o ORDER BY o.organizationCode ASC, o.orgId ASC SKIP $skip LIMIT $limit {RETURN_ORG}"
        );
        let built = q.bind(query(&cypher).param("skip", offset).param("limit", limit));
        let mut stream = self.graph.execute(built).await?;
        let mut orgs = Vec::new();
        while let Some(row) = stream.next().await? {
            orgs.push(row_to_org(&row)?);
        }
        Ok((orgs, total))
    }
}

/// Outcome of an organisation merge (curator-confirmed dedup). Distinguishes the
/// two "missing node" cases so the resolver can report a precise `NOT_FOUND`.
pub enum MergeResult {
    /// Merge applied: `survivor` post-merge + how many incoming edges moved.
    Merged {
        survivor: Organization,
        repointed: i64,
    },
    /// No `:Organization` with the survivor id.
    SurvivorMissing,
    /// No `:Organization` with the duplicate id.
    DuplicateMissing,
}

impl OrganizationRepo<'_> {
    /// Merge `duplicate_id` into `survivor_id` within an open transaction: move
    /// every incoming edge off the duplicate onto the survivor (preserving
    /// relationship type and properties), stamp the survivor's audit fields, then
    /// delete the duplicate. Runs on the caller's [`Txn`] so it commits or rolls
    /// back atomically (DES-004 §7).
    ///
    /// The re-point is type-agnostic (`$(type(r))` dynamic relationship type), so
    /// `bms-core` merges organisations without knowing which subdiscipline owns a
    /// given incoming edge (e.g. entomology's `DEPOSITED_AT`).
    pub async fn merge(
        txn: &mut Txn,
        survivor_id: &str,
        duplicate_id: &str,
        caller: &str,
    ) -> Result<MergeResult> {
        // Both endpoints must exist; the merge itself uses non-optional MATCHes,
        // so check first to tell the two missing cases apart.
        let mut existence = txn
            .execute(
                query(
                    "OPTIONAL MATCH (s:Organization {orgId: $s}) \
                     OPTIONAL MATCH (d:Organization {orgId: $d}) \
                     RETURN s IS NOT NULL AS sExists, d IS NOT NULL AS dExists",
                )
                .param("s", survivor_id)
                .param("d", duplicate_id),
            )
            .await?;
        let row = existence
            .next(txn.handle())
            .await?
            .context("existence probe returned no row")?;
        if !row.get::<bool>("sExists")? {
            return Ok(MergeResult::SurvivorMissing);
        }
        if !row.get::<bool>("dExists")? {
            return Ok(MergeResult::DuplicateMissing);
        }

        // Re-point incoming edges (aggregating inside the subquery so the zero-edge
        // case still yields one row and the duplicate is still deleted), stamp the
        // survivor, drop the duplicate.
        let mut stream = txn
            .execute(
                query(
                    "MATCH (survivor:Organization {orgId: $s}) \
                     MATCH (dup:Organization {orgId: $d}) \
                     CALL { \
                       WITH survivor, dup \
                       OPTIONAL MATCH (n)-[r]->(dup) \
                       WITH survivor, n, r WHERE r IS NOT NULL \
                       CREATE (n)-[r2:$(type(r))]->(survivor) SET r2 = properties(r) \
                       DELETE r \
                       RETURN count(r2) AS moved \
                     } \
                     WITH survivor, dup, moved \
                     SET survivor.updatedBy = $by, survivor.updatedAt = datetime() \
                     WITH survivor, dup, moved \
                     DETACH DELETE dup \
                     RETURN moved, survivor.orgId AS orgId, \
                            survivor.organizationCode AS organizationCode, \
                            survivor.name AS name, survivor.country AS country",
                )
                .param("s", survivor_id)
                .param("d", duplicate_id)
                .param("by", caller),
            )
            .await?;
        let row = stream
            .next(txn.handle())
            .await?
            .context("merge returned no row")?;
        Ok(MergeResult::Merged {
            survivor: Organization {
                org_id: row.get("orgId")?,
                organization_code: row.get("organizationCode")?,
                name: row.get("name")?,
                country: row.get("country")?,
            },
            repointed: row.get("moved")?,
        })
    }
}

// --- shared row mappers + count -------------------------------------------

async fn scalar(graph: &Graph, q: Query) -> Result<i64> {
    let mut stream = graph.execute(q).await?;
    Ok(match stream.next().await? {
        Some(row) => row.get::<i64>("c")?,
        None => 0,
    })
}

fn row_to_person(row: &Row) -> Result<Person> {
    Ok(Person {
        person_id: row.get("personId")?,
        person_code: row.get("personCode")?,
        display_name: row.get("displayName")?,
        first_name: row.get("firstName")?,
        last_name: row.get("lastName")?,
        email: row.get("email")?,
        country: row.get("country")?,
    })
}

fn row_to_group(row: &Row) -> Result<Group> {
    Ok(Group {
        group_id: row.get("groupId")?,
        group_code: row.get("groupCode")?,
        display_name: row.get("displayName")?,
    })
}

fn row_to_org(row: &Row) -> Result<Organization> {
    Ok(Organization {
        org_id: row.get("orgId")?,
        organization_code: row.get("organizationCode")?,
        name: row.get("name")?,
        country: row.get("country")?,
    })
}
