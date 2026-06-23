//! People & organisation browse GraphQL surface (DES-004 §17, core slice F3-03).
//! `Person`/`Group`/`Organization` types + their `*(id)` / `*List` queries
//! (all VIEWER+). Plain objects — no nested edges in this slice.
//!
//! The `Agent` interface (Person | Group) is deferred to F3-04 (first referenced
//! by `Specimen.preparedBy` / `CollectionEvent.collectedBy`); `displayName` is a
//! plain field on `Person`/`Group` meanwhile.

use async_graphql::connection::{Connection, Edge, EmptyFields};
use async_graphql::{
    Context, InputObject, Interface, Object, OutputType, Result, SimpleObject, ID,
};
use neo4rs::Graph;

use super::StringFilter;
use crate::api::auth::{authenticated, coded_error, codes};
use crate::domain::people::{Agent as DomainAgent, Group, Organization, Person};
use crate::repositories::people::{
    GroupQuery as GroupRepoQuery, GroupRepo, OrganizationQuery as OrgRepoQuery, OrganizationRepo,
    PersonQuery as PersonRepoQuery, PersonRepo,
};

const PERSON_PREFIX: &str = "person_";
const GROUP_PREFIX: &str = "group_";
const ORG_PREFIX: &str = "organization_";

const DEFAULT_PAGE: i32 = 20;
const MAX_PAGE: i32 = 100;

// --- objects ---------------------------------------------------------------

#[derive(SimpleObject)]
#[graphql(name = "Person")]
pub struct PersonObject {
    pub id: ID,
    pub person_code: String,
    pub display_name: String,
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub email: Option<String>,
    pub country: Option<String>,
}

impl From<Person> for PersonObject {
    fn from(p: Person) -> Self {
        Self {
            id: ID(format!("{PERSON_PREFIX}{}", p.person_id)),
            person_code: p.person_code,
            display_name: p.display_name,
            first_name: p.first_name,
            last_name: p.last_name,
            email: p.email,
            country: p.country,
        }
    }
}

#[derive(SimpleObject)]
#[graphql(name = "Group")]
pub struct GroupObject {
    pub id: ID,
    pub group_code: String,
    pub display_name: String,
}

impl From<Group> for GroupObject {
    fn from(g: Group) -> Self {
        Self {
            id: ID(format!("{GROUP_PREFIX}{}", g.group_id)),
            group_code: g.group_code,
            display_name: g.display_name,
        }
    }
}

#[derive(SimpleObject)]
#[graphql(name = "Organization")]
pub struct OrganizationObject {
    pub id: ID,
    pub organization_code: String,
    pub name: String,
    pub country: Option<String>,
}

impl From<Organization> for OrganizationObject {
    fn from(o: Organization) -> Self {
        Self {
            id: ID(format!("{ORG_PREFIX}{}", o.org_id)),
            organization_code: o.organization_code,
            name: o.name,
            country: o.country,
        }
    }
}

/// The `Agent` interface (`Person` | `Group`) — the `:Agent` umbrella in the
/// graph. Exposes the common `id`/`displayName` so resolvers returning an agent
/// (e.g. `Specimen.preparedBy`, `Determination.determinedBy`) can be read
/// without a type fragment. Subdiscipline crates name this type for their own
/// agent edges (the one-way `entomology → core` dependency).
#[derive(Interface)]
#[graphql(
    field(name = "id", ty = "&ID"),
    field(name = "display_name", ty = "&String")
)]
pub enum Agent {
    Person(PersonObject),
    Group(GroupObject),
}

impl From<DomainAgent> for Agent {
    fn from(a: DomainAgent) -> Self {
        match a {
            DomainAgent::Person(p) => Agent::Person(p.into()),
            DomainAgent::Group(g) => Agent::Group(g.into()),
        }
    }
}

// --- filters ---------------------------------------------------------------

#[derive(InputObject, Default)]
pub struct PersonFilter {
    /// Matched against `displayName` (`contains`).
    pub name: Option<StringFilter>,
    pub code: Option<StringFilter>,
    pub country: Option<String>,
}

#[derive(InputObject, Default)]
pub struct GroupFilter {
    pub name: Option<StringFilter>,
    pub code: Option<StringFilter>,
}

#[derive(InputObject, Default)]
pub struct OrganizationFilter {
    pub name: Option<StringFilter>,
    pub code: Option<StringFilter>,
    pub country: Option<String>,
}

// --- query fragment --------------------------------------------------------

/// People & organisation browse; merged into the root `Query` via `CoreQuery`.
#[derive(Default)]
pub struct PeopleQuery;

#[Object]
impl PeopleQuery {
    #[graphql(guard = "authenticated()")]
    async fn person(&self, ctx: &Context<'_>, id: ID) -> Result<Option<PersonObject>> {
        let pid = decode_id(&id, PERSON_PREFIX)?;
        Ok(PersonRepo::new(graph(ctx)?)
            .find_by_id(&pid)
            .await
            .map_err(internal)?
            .map(PersonObject::from))
    }

    #[graphql(guard = "authenticated()")]
    async fn person_list(
        &self,
        ctx: &Context<'_>,
        filter: Option<PersonFilter>,
        first: Option<i32>,
        after: Option<String>,
    ) -> Result<Connection<String, PersonObject, EmptyFields, EmptyFields>> {
        let f = filter.unwrap_or_default();
        let rq = PersonRepoQuery {
            name_contains: f.name.and_then(|s| s.contains),
            code_eq: f.code.and_then(|s| s.eq),
            country_eq: f.country,
        };
        let (limit, start) = page_args(first, after.as_deref())?;
        let (rows, total) = PersonRepo::new(graph(ctx)?)
            .list_page(&rq, limit, start)
            .await
            .map_err(internal)?;
        Ok(counted_connection(
            rows.into_iter().map(PersonObject::from).collect(),
            start,
            total,
        ))
    }

    #[graphql(guard = "authenticated()")]
    async fn group(&self, ctx: &Context<'_>, id: ID) -> Result<Option<GroupObject>> {
        let gid = decode_id(&id, GROUP_PREFIX)?;
        Ok(GroupRepo::new(graph(ctx)?)
            .find_by_id(&gid)
            .await
            .map_err(internal)?
            .map(GroupObject::from))
    }

    #[graphql(guard = "authenticated()")]
    async fn group_list(
        &self,
        ctx: &Context<'_>,
        filter: Option<GroupFilter>,
        first: Option<i32>,
        after: Option<String>,
    ) -> Result<Connection<String, GroupObject, EmptyFields, EmptyFields>> {
        let f = filter.unwrap_or_default();
        let rq = GroupRepoQuery {
            name_contains: f.name.and_then(|s| s.contains),
            code_eq: f.code.and_then(|s| s.eq),
        };
        let (limit, start) = page_args(first, after.as_deref())?;
        let (rows, total) = GroupRepo::new(graph(ctx)?)
            .list_page(&rq, limit, start)
            .await
            .map_err(internal)?;
        Ok(counted_connection(
            rows.into_iter().map(GroupObject::from).collect(),
            start,
            total,
        ))
    }

    #[graphql(guard = "authenticated()")]
    async fn organization(&self, ctx: &Context<'_>, id: ID) -> Result<Option<OrganizationObject>> {
        let oid = decode_id(&id, ORG_PREFIX)?;
        Ok(OrganizationRepo::new(graph(ctx)?)
            .find_by_id(&oid)
            .await
            .map_err(internal)?
            .map(OrganizationObject::from))
    }

    #[graphql(guard = "authenticated()")]
    async fn organization_list(
        &self,
        ctx: &Context<'_>,
        filter: Option<OrganizationFilter>,
        first: Option<i32>,
        after: Option<String>,
    ) -> Result<Connection<String, OrganizationObject, EmptyFields, EmptyFields>> {
        let f = filter.unwrap_or_default();
        let rq = OrgRepoQuery {
            name_contains: f.name.and_then(|s| s.contains),
            code_eq: f.code.and_then(|s| s.eq),
            country_eq: f.country,
        };
        let (limit, start) = page_args(first, after.as_deref())?;
        let (rows, total) = OrganizationRepo::new(graph(ctx)?)
            .list_page(&rq, limit, start)
            .await
            .map_err(internal)?;
        Ok(counted_connection(
            rows.into_iter().map(OrganizationObject::from).collect(),
            start,
            total,
        ))
    }
}

// --- helpers ---------------------------------------------------------------

fn graph<'a>(ctx: &Context<'a>) -> Result<&'a Graph> {
    ctx.data::<Graph>()
        .map_err(|_| coded_error("INTERNAL", "database unavailable"))
}

fn decode_id(id: &ID, prefix: &str) -> Result<String> {
    id.as_str()
        .strip_prefix(prefix)
        .map(str::to_owned)
        .ok_or_else(|| coded_error(codes::NOT_FOUND, "not a valid id for this type"))
}

/// Resolve `(limit, start_offset)` from Relay args (forward pagination).
fn page_args(first: Option<i32>, after: Option<&str>) -> Result<(i64, i64)> {
    let limit = first.unwrap_or(DEFAULT_PAGE).clamp(1, MAX_PAGE) as i64;
    let start = match after {
        Some(c) => {
            c.parse::<i64>()
                .map_err(|_| coded_error(codes::NOT_FOUND, "invalid cursor"))?
                + 1
        }
        None => 0,
    };
    Ok((limit, start))
}

/// Build a forward connection from a counted page (start offset + total).
fn counted_connection<T: OutputType>(
    nodes: Vec<T>,
    start: i64,
    total: i64,
) -> Connection<String, T, EmptyFields, EmptyFields> {
    let has_next = start + (nodes.len() as i64) < total;
    let mut conn = Connection::new(start > 0, has_next);
    for (i, node) in nodes.into_iter().enumerate() {
        conn.edges
            .push(Edge::new((start + i as i64).to_string(), node));
    }
    conn
}

fn internal(e: anyhow::Error) -> async_graphql::Error {
    tracing::error!(error = ?e, "people repository error");
    coded_error("INTERNAL", "internal error")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_prefixes_round_trip() {
        let p = PersonObject::from(Person {
            person_id: "01P".into(),
            person_code: "noguera_fa".into(),
            display_name: "F. A. Noguera".into(),
            first_name: Some("Felipe".into()),
            last_name: Some("Noguera".into()),
            email: None,
            country: Some("MX".into()),
        });
        assert_eq!(p.id.as_str(), "person_01P");
        assert_eq!(decode_id(&p.id, PERSON_PREFIX).unwrap(), "01P");
        assert!(decode_id(&p.id, ORG_PREFIX).is_err());
    }

    #[test]
    fn page_args_and_connection() {
        assert_eq!(page_args(None, None).unwrap(), (20, 0));
        assert_eq!(page_args(Some(5), Some("9")).unwrap(), (5, 10));
        assert!(page_args(Some(5), Some("x")).is_err());

        let conn = counted_connection(vec!["a", "b"], 0, 5);
        assert_eq!(conn.edges.len(), 2);
        assert_eq!(conn.edges[0].cursor, "0");
        // start(0)+len(2) < total(5) ⇒ has next page.
        let last = counted_connection(vec!["e"], 4, 5);
        assert_eq!(last.edges[0].cursor, "4");
    }
}
