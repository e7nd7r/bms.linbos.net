//! API layer (entomology) — its own GraphQL + REST surface, merged with the
//! other contexts at the `app` axum front door (DES-001). F3-02 lands the
//! entomology browse: `Specimen`/`CollectionEvent`/`Locality` + `EntomologyQuery`.

pub mod graphql;
pub mod rest;

/// The entomology root-`Query` fragment; the app merges it into the root.
pub use graphql::EntomologyQuery;

/// Attach entomology's request-scoped DataLoaders to a GraphQL request
/// (DES-004 §8). Called by the app's GraphQL handler, once per request.
pub use graphql::loaders::attach as attach_loaders;
