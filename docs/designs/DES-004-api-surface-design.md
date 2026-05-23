---
title: "DES-004: API Surface Design (Phase C — Backend HTTP Contract)"
date: 2026-05-21
status: draft
iteration: 18
author: Esteban Dorador
tags: [design, bms, api, graphql, rest, axum, async-graphql, conventions, phase-c, observability, opentelemetry]
priority: high
related_adrs: []
related_designs: [DES-001, DES-002, DES-005, DES-007, DES-008]
changelog:
  - 2026-05-21 (v1): Initial draft — Phase 1 (Problem Discovery + decisions).
    Comprehensive scope: locks every open API question DES-001 deferred to
    Phase C — pagination, filtering, sorting, errors, transactions, N+1,
    observability, rate limiting, depth/complexity, media TTL/renditions,
    auth surface, REST inventory, versioning. Concludes with a concrete
    Species-browse schema as the applied example that the first vertical
    slice will implement (proves the conventions land before we scale to
    other entities).
  - 2026-05-22 (v18): **Restructured under EPIC002 with sub-design ownership.**
    The API work breaks into four features under a new **EPIC002 — Backend
    API (Phase C)** epic: F1 scaffold, F2 auth, F3 implementation, F4
    media. **DES-004 owns only the slice lists for F1 and F3** (the
    sections it designs). F2 moves to a new **[DES-007 — Authentication
    & Authorization](DES-007-authentication-authorization.md)** that
    consolidates DES-006 (Identity Providers) + DES-004 §14 (`:User`,
    roles, audit-by-stamp, user-management GraphQL); DES-006 is
    superseded with a header note. F4 moves to a new **[DES-008 —
    Multi-Modal Media](DES-008-multi-modal-media.md)** that supersedes
    DES-003 with a polymorphic media model ready for image / audio /
    video / 3D types (image is the only concrete v1 implementation;
    the model + semantics are pre-shaped for the others). DES-004 §14
    collapses to a one-paragraph pointer to DES-007. Build-path slice
    numbering renames every `EPIC001-F3-NN` to the
    `EPIC002-F<feature>-NN` scheme. No semantic changes to any
    decisions; this is structural reorganisation so each design doc
    owns its own build path.
  - 2026-05-21 (v17): **§12 max depth bumped 10 → 15.** GraphQL depth
    counts every nested field, including the 2-level Relay connection
    wrappers (`edges` → `node`) and the 1-level extension-namespace
    bridge (`species.entomology`). A realistic curator query — list of
    species with each species's specimens and their collecting
    localities — lands at depth 10 exactly, which means the original
    cap rejected legitimate workflows. 15 leaves comfortable margin
    (~2–3 levels of headroom past the busiest common shape) while still
    catching the bug case (accidentally-recursive `parent { parent {
    parent ... } }` chains past 12 ranks). Also clarified that depth
    limiting is the **bug-catcher**, complexity limiting is the real
    **cost defence** — most depth-N queries do almost no work
    (dataloader batches across siblings), while a single
    `first: 100`-times-three-nested-connections query blows the
    complexity budget. Complexity stays at 1000; introspection off in
    prod; `@defer`/`@stream` unsupported — all unchanged.
  - 2026-05-21 (v16): **§11 caching language hardened to match §10's
    posture.** v11 already said "None in v1" but hedged with "Revisit
    in Phase D" — replaced with the same `Revisit when ...` framing
    used by §10. No semantic change to behaviour; the wording now
    matches §10's deferral pattern so the two sections read as
    consistent "out of scope" stubs rather than "definitely coming
    next phase." Caching headers (`Cache-Control: no-store`,
    media-presign passthrough) unchanged.
  - 2026-05-21 (v15): **§10 rate limiting deferred out of v1.** The three
    concerns rate limiting normally addresses are covered elsewhere or
    inapplicable at Linbos scale: password brute force → DES-006 per-
    credential exponential lockout (stays); adversarial GraphQL query
    cost → §12 depth + complexity limits (stays); public anonymous
    flooding → not applicable (every endpoint except `/health`,
    `/readyz`, `/metrics`, `Query.capabilities` requires a valid JWT).
    §10 collapses to a one-paragraph "out of scope, revisit when" stub.
    `bms.rate_limit.throttled_total` removed from the §9 metrics table.
    `tower-governor` removed from the §16 lifecycle diagram. `RATE_LIMITED`
    stays in the §18 registry but is annotated "may be returned by an
    upstream gateway; not emitted by the API in v1."
  - 2026-05-21 (v14): **§9 observability hardened.** Seven additions:
    **(a)** **`graphql.operation_name` cardinality capped** — anonymous
    queries rejected in production (`OPERATION_NAME_REQUIRED`); the
    metric label folds the long tail into `operation_name="other"`
    after a top-N threshold. Closes an adversarial cardinality bomb.
    **(b)** **OTel init-failure policy locked**: fail-fast at startup
    (deploy fails so the operator notices), never-fail at runtime (a
    mid-flight Collector outage queues + drops; the API keeps serving).
    **(c)** **Separate log-level threshold for the OTLP sink** —
    `BMS_OTEL_LOG_LEVEL` (default `info`, settable to `warn` for
    production noise reduction) is independent from the stdout sink's
    `OTEL_LOG_LEVEL`. Two levers, one for each pipeline. **(d)**
    **Cardinality bounds enumerated per instrument** — table makes the
    "label sets are bounded" claim concrete; PR authors can no longer
    silently add an unbounded `bms.user_id` label. **(e)** **Histogram
    bucket boundaries** specified for non-latency histograms (the
    `bms.cypher.dataloader.batch_size` histogram needs `1, 5, 10, 50,
    100, 500, 1000+` buckets, not the default ~ms latency buckets).
    **(f)** **Loader-span policy** explicit — batched `load()`
    invocations get their own span at request-root level (`#[tracing::
    instrument]` on every loader's `load` method); per-resolver →
    batched-load arrows are deferred until a real debugging need
    surfaces (OTel Span Links is the standard mechanism when we get
    there). **(g)** Head-sampling forward note — for Linbos-scale v1,
    `parentbased_always_on` + Collector tail-sampling is fine; revisit
    head sampling (`parentbased_traceidratio`) when traffic to a paid
    OTLP backend becomes the cost driver.
  - 2026-05-21 (v13): **§8 loader pattern hardened.** Five concrete
    additions: **(a)** **Paginated-children boundary documented** — the
    simple DataLoader shape works for unconditional 1-to-1 / 1-to-N
    edges; paginated children (`SpeciesEntomologyExt.specimens(first,
    after)`) are query-shaped per call and run their own Cypher. v1
    accepts the N+1 risk on paginated children, watches the species-list-
    with-thumbnails workflow in profiling, and escalates to a custom
    batched paginated loader only if the cost is real. **(b)** **Batch
    size capped at 1000** — the loader transparently splits larger
    inputs into sequential sub-batches, protecting Bolt protocol limits
    and Neo4j's `IndexSeekByValues` runtime under adversarial query
    shapes. **(c)** **Naming + return-shape table** — forward loaders
    (`<Target>By<EdgeName>Id`) return `Result<Option<Target>>`; reverse
    loaders (`<Targets>By<Source>Id`) return `Result<Vec<Target>>`;
    via-event loaders (`<Targets>By<Source>Via<Event>`) cover edges
    mediated by an event node (e.g. specimen → taxon goes through
    `:Determination`). Always plural for N. **(d)** **Request-scoped
    cache lifetime** is explicit — loaders die with the request, no
    cross-request memoisation, no stale-while-revalidate. **(e)**
    **Cross-discipline visibility** — loaders that `bms-core` exposes
    are part of its public API so subdiscipline crates can use them;
    `pub(crate)` would silently break the entomology resolvers.
  - 2026-05-21 (v12): **§6/§18 error layering reworked into an HTTP-first
    waterfall.** v11 followed the GraphQL-spec convention of "HTTP always
    200, semantics in errors[]" — operationally weak: proxies, CDNs,
    monitoring counters, and browser dev tools all key off HTTP status
    natively, and the 200-always rule throws that away. v12 lets HTTP
    status reflect the outcome **when unambiguous** (single root field
    succeeded → 200; single root field failed → the code's mapped status,
    e.g. 404/409/422; protocol-level / operation-level errors → 4xx/5xx),
    and only falls back to 200 for the genuinely mixed multi-root case
    where some root fields succeeded and others failed. Five concrete
    changes: **(a)** **`category` dropped from `extensions`** — HTTP
    status already carries that role natively; keeping both was
    redundant. **(b)** **`requestId` added to every error envelope**,
    mirroring the `X-Request-Id` response header so curators can paste
    references directly from the on-screen message. **(c)** **`INTERNAL`
    error redaction policy** locked in — the response carries only the
    generic message and the request id; the original Rust error string
    never leaves the structured log. **(d)** §18 registry gains an HTTP
    column (per-code status) and a Scope column (`field` / `operation`)
    so clients know whether to render an inline error or a global one.
    **(e)** Spec-compliance note: custom metadata stays under
    `extensions` per the GraphQL spec — `code`, `requestId`, `details`
    are the only keys. REST keeps RFC 7807 unchanged.
  - 2026-05-21 (v11): **§5 sort framework hardened.** Four additions:
    **(a)** Default `orderBy` per top entity documented in a single table
    so each crate's owner picks consistently rather than each list field
    inventing its own. **(b)** Sort fields may reference **at most one
    outgoing edge** from the listed entity (e.g. specimen-by-collection-
    event-date is allowed; specimen-by-locality-of-collection-event-of is
    not). Keeps the resulting Cypher tractable and one-index-friendly.
    **(c)** Aggregate-based sort (`SPECIMEN_COUNT`, `IMAGE_COUNT`, …)
    explicitly excluded for v1; revisit only with a denormalised counter
    maintained at the mutation layer. **(d)** Locale-aware collation
    deferred as Open Question 7 — the §5 framework is shaped so adding
    it later means one optional `locale: String` argument on the list
    field, not a re-architecture. No semantic changes; this is the
    skeleton callers will rely on.
  - 2026-05-21 (v10): **§4 filter primitives completed.** Four concrete
    additions: **(a)** `StringFilter` operators are **case-insensitive by
    default** — `eq`, `ne`, `in`, `contains`, `startsWith` all use
    case-folded comparison. Catalogue search is curator-facing; case
    sensitivity is the wrong default for that audience. Exact-case
    semantics survive only on the dedicated researcher-code lookups
    (`taxonCode`, `specimenCode`, …) which use exact-equality against
    indexed unique fields where the curator knows the canonical form.
    **(b)** `IntFilter` and `FloatFilter` defined with the standard
    comparison operators (`eq`, `ne`, `in`, `lt`, `lte`, `gt`, `gte`).
    Used by `elevation`, `year`, `bytes`, `latitude`, `longitude`, etc.
    **(c)** `isNull: Boolean` operator added to every leaf filter
    primitive — lets curators ask "every record where this field is
    blank" (workflow surfaced by Phase B Finding #19). **(d)** `DateRange`
    defined: inclusive on both bounds (`from <= date <= to`), both
    fields nullable for open-ended ranges. No semantic change to the
    surrounding filter shape — these are the leaf inputs §4 referenced
    but never spelled out.
  - 2026-05-21 (v9): **§2 conventions deepened.** Six concrete additions
    from the section-by-section review: **(1)** `Node` interface adopted
    and `Query.node(id: ID!): Node` added to `bms-core`'s root for
    Relay-style cache normalisation across mature GraphQL clients. **(1a)**
    Global object IDs are **type-prefixed at the API boundary** —
    `species_01KS...`, `specimen_01KS...`, etc. — so the `node(id)`
    resolver dispatches by prefix without a per-type Cypher scan. Raw
    Neo4j surrogates stay bare ULIDs internally. **(2)** `Agent` changes
    from a union (`Person | Group`) to an **interface** with a common
    `displayName: String!` so callers can read it without fragmenting on
    type. **(3)** Custom scalars block added: `DateTime` (RFC 3339), `Date`
    (RFC 3339 date-only), `JSON` (for the rare opaque-object payload).
    **(4)** `@deprecated` clarified as advisory only — removal is at the
    owning developer's discretion in some future major. **(5)**
    **Researcher-control codes promoted to first-class** on every top
    entity (`Taxon.taxonCode`, `Specimen.specimenCode`,
    `CollectionEvent.collectionCode`, `Locality.localityCode`,
    `Person.personCode`, `Group.groupCode`, `Organization.organizationCode`,
    `Reference.referenceCode`). Required, unique per label, mutable by
    curators, filterable. Resolves Open Question 1 (`catalogCode`). **(6)**
    **Both `legacyRef` AND `legacyKey` dropped** — not just from the API
    but from the data model. Once researcher codes are the curator anchor
    and ULIDs the immutable internal anchor, the legacy provenance fields
    are dead weight. The graph-model changes are captured in
    [DES-002.001 — Researcher Codes & Legacy-Provenance Drop](DES-002.001-researcher-codes-and-legacy-provenance.md)
    (renames `recordCode → taxonCode`, `locallityCode → localityCode`,
    `shortName → personCode/groupCode/organizationCode`; drops both
    legacy properties; documents the ETL refactor where the MERGE
    key switches from `legacyKey` to `<entity>Code`). Consequence:
    re-migrating the catalogue (if a future model change ever requires
    it) will assign fresh ULIDs; URLs that reference ULIDs are not stable
    across re-migrations. URLs that reference researcher codes (the
    curator-facing identifiers) remain stable, so the UI should prefer
    those in public paths. ETL MERGE keys for top entities switch to
    `<entity>Code`; non-top entities (Image, Determination, Note) are
    fully regenerated on every disposable-ETL run, matching the existing
    "disposable migration" model. §17 worked schema updated to reflect
    all of the above.
  - 2026-05-21 (v8): **§1 route inventory completed.** v7 added auth-layer
    routes via DES-006 but §1's table still listed only six routes. v8 adds
    `POST /v1/auth/login` and `GET /v1/auth/local/jwks` (plus a note about
    the optional `POST /v1/auth/workos/callback`). New "Auth" column makes
    the role gate visible inline (`public`, `VIEWER+`, `EDITOR+`, `per-field
    guards`). `GET /graphql` clarified as the GraphiQL playground (dev only),
    not a query-via-GET path. `/metrics` row carries an explicit
    network-policy caveat. No semantic changes — every gate already existed
    in §14 / DES-006; v8 only surfaces them where they should have been
    visible from the start. (Operator concern on `/metrics` exposure
    parked; revisit when a network-policy story exists.)
  - 2026-05-21 (v7): **Identity-provider abstraction extracted to DES-006.**
    v6 implicitly assumed a single OIDC provider. v7 makes the assumption
    explicit-and-removed: `:User`'s join key becomes the composite
    `(providerId, subject)`; *which* providers exist and *how* they verify
    is owned by [DES-006 — Identity Providers](DES-006-identity-providers.md).
    DES-004 §14 retains the *authorization* model (roles, capability matrix,
    self-edit guards, audit-by-stamp, user-management mutations); DES-006
    owns the *authentication* layer (`IdentityProvider` trait, provider
    registry, issuer dispatch, local username/password, WorkOS, future
    providers). No change to the GraphQL schema beyond `User.providerId:
    String!` being exposed (admin-visible). Build path's F3-01b shrinks to
    authorization-only; identity sourcing moves to F3-01c/F3-01d in DES-006.
  - 2026-05-21 (v6): **Authorization moved into the API — `:User` entity +
    three roles.** Supersedes the DES-001 §6 stance ("API-layer authentication
    only, no `:User` nodes, authorization at the gateway"). The catalogue now
    needs in-app authorization, so v6 adds a `:User` node in `bms-core` keyed
    on the OIDC `sub` claim, and a flat three-role model — `VIEWER` (read),
    `EDITOR` (read + domain mutations), `ADMIN` (+ user management). §14
    rewritten "Authentication" → "Authentication & Authorization": IdP still
    owns authentication (token issuance / verification), the `:User` node owns
    authorization (role lookup by subject). Role enforced via async-graphql
    field guards + a REST middleware check. `Query.me`, `Query.users`,
    `Mutation.{createUser,updateUserRole,setUserStatus}` added. Unknown
    subjects rejected by default (`USER_NOT_PROVISIONED`); opt-in
    auto-provisioning as `VIEWER`; first admin bootstrapped via env. Non-Goals
    updated (per-record ACLs and IdP-side SCIM/group sync stay out). Error
    registry gains `FORBIDDEN`, `USER_DISABLED`, `USER_NOT_PROVISIONED`.
    Build path gains F3-01b (user/role slice). Graph-model additions
    (`:User`, `:LocalCredential`, audit-by-stamp fields on every top
    entity) captured in [DES-002.002 — User & Audit Subgraph](DES-002.002-user-and-audit-subgraph.md);
    DES-001 §6 is now superseded.
  - 2026-05-21 (v5): **Reusable taxon-subtree (hop) filter.** v4 had
    `taxonAncestorId: ID` on `SpecimenFilter` — unbounded ancestor walk,
    occasionally too permissive (no way to say "this genus, direct species
    only, not subspecies / forms"). v5 introduces a single reusable
    `TaxonSubtreeFilter` input in `bms-core` with `rootTaxonId`, `maxDepth`
    (null = unbounded; 0 = exact match), `includeSynonyms`, `includeRoot`.
    Mounts on every entity filter that meaningfully scopes by taxon:
    `SpecimenFilter.taxonInSubtree`, `TaxonFilter.inSubtree`,
    `DeterminationFilter.taxonInSubtree`, `ImageFilter.taxonInSubtree`,
    `CollectionEventFilter.specimenTaxonInSubtree`. The exact-match `taxonId:
    ID` sugar stays on `SpecimenFilter` for the common path. Resolves
    Open Question 6 (synonym-inclusive is the default, configurable per
    query). Cypher implementation pattern documented inline (bounded
    variable-length match `*..maxDepth` for performance predictability).
  - 2026-05-21 (v4): **Top-level entity queries clarified.** v3 made the
    `#[ComplexObject]` pattern explicit for extending core types but left the
    *Query root* composition implicit, with the practical consequence that the
    first slice could not paginate specimens directly — only via the species
    traversal. v4 adds a §2 subsection covering the two distinct composition
    axes (`MergedObject` for the Query/Mutation roots vs `#[ComplexObject]` for
    extending typed objects across crates), and pulls the entomology top-level
    queries (`specimen(id)`, `specimenList`, `collectionEventList`,
    `localityList`) into the §17 first-slice schema and the F3-02b build-path
    scope. The two patterns serve different purposes and intentionally do *not*
    overlap: roots compose by merge (no `extend type Query` directive), typed
    objects extend via complex impls.
  - 2026-05-21 (v3): **Core / subdiscipline coupling fixed at the schema layer.**
    v1 / v2 had `Species.specimens: SpecimenConnection!` as a direct field, which
    forces `bms-core` to depend on entomology-specific types and inverts the
    one-way dependency mandated by DES-001 §3. Replaced with the
    **extension-namespace pattern**: core types only reference other core types;
    each subdiscipline crate adds a single namespace field via async-graphql's
    `#[ComplexObject]` cross-crate extension (`Species.entomology:
    SpeciesEntomologyExt!`). All entomology-specific traversals — specimens,
    collection events, localities — hang off `*.entomology`. §2 gains a new
    subsection "Cross-crate schema composition" describing the pattern; §17
    first-slice schema is restructured to match (core vs entomology split called
    out explicitly, including a file-layout sketch); build path picks up a new
    F3-02b slice that lands the entomology extension on top of the core
    Species browse. Symmetric with DES-002's data-model namespacing
    (`:Specimen:Entomology`, `:Locality:Entomology`, etc.).
  - 2026-05-21 (v2): **Observability promoted to first-class OpenTelemetry**
    across all three signals (traces, metrics, logs). §9 rewritten: OTLP
    exporter wired and enabled by default whenever `OTEL_EXPORTER_OTLP_ENDPOINT`
    is set; OTel SDK is the source of truth for instrumentation, with a
    Prometheus pull exporter mounted in parallel at `/metrics` for ops who
    prefer scrape-based collection; `tracing` events bridged to the OTel
    logs signal via `opentelemetry-appender-tracing`; HTTP semantic
    conventions (OTel 1.23+) applied to span attributes; W3C trace-context
    propagation in/out; sampling delegated to the Collector. §16 lifecycle
    diagram and build-path F3-01 updated to match. Collector deployment
    topology added as Open Question 5 (operational, not blocking).
---

# DES-004: API Surface Design (Phase C — Backend HTTP Contract)

## Overview

DES-001 locked the **framework** for the Phase-C backend (`axum` + `async-graphql`
+ `neo4rs`, single front door, code-first GraphQL composed from per-crate
fragments). DES-001 deliberately stopped at the framework choice and deferred the
**contract** — pagination shape, filter shape, error envelope, transaction
boundaries, observability surface — to Phase C.

This document is that contract. It is **comprehensive by design**: every open API
question is decided here in v1, so the first vertical slice and every slice that
follows speak the same dialect. Per-feature schemas (species, specimens,
localities, etc.) still live in their owning crates; this doc locks the cross-cutting
conventions those schemas must follow.

DES-001 §"Phase C" gating language ("only after model migration fully validated")
is now satisfied — Phase B merged on `main` 2026-05-21, the catalogue is loaded,
the data-quality report is published. Phase C may begin.

## Scope

- All HTTP routes the BMS backend exposes (GraphQL + REST).
- Conventions and shapes only — concrete per-type schema fragments live in their
  owning crate, with one fully-worked example below for the first vertical slice
  (Species browse).
- Operational surfaces strictly tied to the API: `/health`, `/readyz`,
  `/metrics`, `/graphql`, `/media/*`.

## Non-Goals

- **Per-record / per-field ACLs.** Authorization is the flat three-role model
  in §14 — `VIEWER`/`EDITOR`/`ADMIN` apply uniformly across the whole
  catalogue. No "user X may edit only family Y" granularity. (v6 note: an
  earlier draft excluded *all* in-app authorization; that is now in scope —
  see §14. What stays out is per-record granularity.)
- **IdP-side user sync (SCIM, directory/group import).** The `:User` node is
  populated by BMS admins, not synced from the identity provider's directory.
  The IdP authenticates; it does not own our role assignments.
- **Operation-level audit trail as a first-class feature.** Mutations stamp
  `updatedBy`/`updatedAt` (§7) so "who last changed this" is answerable, but a
  full append-only audit log / history view is a later concern.
- GraphQL federation. Single graph, single service.
- GraphQL subscriptions in v1. Deferred — revisit when multi-curator
  real-time collaboration (e.g. a shared dedup queue) becomes a requirement
  (see Open Question 3).
- Admin UI bundling, asset pipelines, frontend routing. Lives in the
  separate admin-UI monorepo (per DES-001 v6).
- Production CDN choice. Stays open; decided when traffic warrants it.

## Decisions

### 1. Front-door layout

A single axum router. One process, one port, one TLS certificate.

| Path | Method | Auth | Source | Purpose |
|---|---|---|---|---|
| `/graphql` | `POST` | per-field guards (§14) | `async-graphql` handler | Primary API. Only `Query.capabilities` (DES-005) is unauthenticated. |
| `/graphql` | `GET` | dev only | `async-graphql` handler | GraphiQL playground — the interactive UI, not a query transport. Disabled in production. |
| `/v1/media/{imageId}/{size}` | `GET` | VIEWER+ | REST handler | Image bytes (presigned-URL redirect, §13) |
| `/v1/media` | `POST` (multipart) | EDITOR+ | REST handler | Upload, returns `objectKey` |
| `/v1/auth/login` | `POST` | public | REST handler | Password-flow login (DES-006). Body: `{providerId, username, password}` → BMS-signed session JWT |
| `/v1/auth/local/jwks` | `GET` | public | REST handler | Public-key JWKS for the local provider's session tokens (DES-006). Uniform with federated providers' JWKS endpoints |
| `/v1/auth/workos/callback` | `POST` | public | REST handler *(optional, F3-01d)* | Server-side code exchange for WorkOS (keeps the client secret off the UI). Default v1 deployment uses UI-driven exchange and does not mount this route |
| `/health` | `GET` | public | Tower middleware | Liveness — always 200 if process is up |
| `/readyz` | `GET` | public | Tower middleware | Readiness — 200 iff Neo4j + S3 reachable |
| `/metrics` | `GET` | public (gate at network) ⚠ | Tower middleware | Prometheus scrape (text format) — protect by network policy at the gateway. Operator concern, see Open Question. |

**`/metrics` exposure**: the route is public at the HTTP layer because
Prometheus scrapers don't carry bearer tokens. The expectation is that the
deployment's gateway / ingress refuses external traffic to `/metrics`,
allowing only the scraper's network namespace. A dedicated metrics port
(separate listener) would be an alternative; see the open operator concern
captured in the v8 changelog.

Why a single router: DES-001 §3 modular-monolith intent. We get clean code
separation by crate without paying the operational cost of multiple deploy units.

### 2. GraphQL schema conventions

- **Library**: `async-graphql` (locked in DES-001). Code-first.
- **Composition**: each crate exposes `QueryFragment` and `MutationFragment`
  types implementing `MergedObject`. The `bms-app` crate merges them into the
  root `Query` and `Mutation`. New crates plug in without touching the root.
- **Naming**:
  - Types: `PascalCase` (`Species`, `CollectionEvent`).
  - Fields and arguments: `camelCase` (`scientificName`, `collectedBy`).
  - Enums: `SCREAMING_SNAKE_CASE` members (`TaxonRank.SPECIES`,
    `SortDirection.ASC`).
  - Input types: `<Type>Filter`, `<Type>Input` (mutations), `<Type>Sort`.
- **`ID!` — type-prefixed at the API boundary**. Every entity carries a
  ULID surrogate internally (`taxonId`, `specimenId`, etc. — see DES-002
  principle 1). At the GraphQL boundary the value is wrapped with a
  lowercase type prefix:
  - `species_01KS241G7JBVHTNJ98K9PWQX4K`
  - `specimen_01KS2GFR4P3M5JFQH7VYCWDK6Z`
  - `person_01KS2HF82N3JK5GYBCVQXHWTSY`
  The prefix is stitched on the way out by the resolver and unstitched on
  the way in by the loader — the raw ULID stays bare in Neo4j. Two
  benefits: (a) the unified `Query.node(id)` resolver dispatches by
  prefix without a per-type Cypher scan; (b) callers and logs can read
  what a given ID *is* without context.
- **No legacy provenance fields.** Neither `legacyKey` nor `legacyRef` is
  carried in the data model or exposed in the API. The researcher code
  (`<entity>Code`, see below) is the curator-facing anchor; the surrogate
  ULID is the immutable internal anchor; nothing else is needed. The
  one-time ETL from legacy MySQL is the only place those legacy
  identifiers are read, and they are not persisted into the BMS graph.
- **Nullability**:
  - Required by the data model → `!`.
  - Required by foreign-key invariants → `!` even when the property is
    technically nullable (e.g. `Specimen.collectionEvent` is non-null because
    every specimen has a `FROM_COLLECTION` edge).
  - Catalogue text fields that are often empty in the legacy data
    (`Specimen.typeStatus`, `Locality.district`) → nullable.
- **Interfaces**:
  - `Node { id: ID! }` — every persisted entity implements this. Enables
    a uniform `Query.node(id: ID!): Node` root resolver (added to
    `bms-core`'s Query fragment) that fetches any entity by its global,
    type-prefixed ID. This is the standard hook Relay/Apollo/urql use to
    normalise their caches by `(typename, id)`. Without it, the same
    `Specimen` fetched from two screens lives in two cache slots; with
    it, edits propagate instantly across the UI.
  - `Agent { id: ID!, displayName: String! }` — **interface** (not a
    union), implemented by `Person` and `Group`. Callers read
    `displayName` directly without fragmenting on type, only opening a
    `... on Person { ... }` fragment when they need type-specific fields.
    Mirrors the `:Agent` umbrella label in DES-002.
- **Custom scalars** (kept minimal):
  - `DateTime` — RFC 3339 timestamps with timezone (e.g. `"2026-05-21T20:30:00Z"`).
  - `Date` — RFC 3339 date-only (e.g. `"2026-05-21"`).
  - `JSON` — opaque object payload, used sparingly. Reserved for fields
    where the shape is genuinely free-form (no use case in v1; flagged
    for future ingestion adapters that may receive arbitrary metadata).
  - Free-form strings stay `String` (no `URL`, `Email` types — less
    ceremony, validators live in the resolver).
- **Directives**:
  - `@deprecated(reason: String!)` is **advisory**. It signals "this
    field/argument may be removed in some future major version" — no
    fixed removal schedule. The owning developer decides when (or if) to
    actually drop it. Clients should treat a `@deprecated` field as still
    functional but plan to migrate.
  - No custom directives in v1.

#### Researcher-control codes (`<entity>Code`)

Every **top entity** carries a curator-facing identifier distinct from
both the surrogate ID and the legacy primary key. These are the codes
researchers maintain in their own collection-management discipline
(specimen labels, catalogue spreadsheets, paper records). They are the
strings the UI shows as the "name" of a record — visitors see
`BTCINS0010620`, not `specimen_01KS...`.

| Entity | Field | Notes |
|---|---|---|
| `Taxon` | `taxonCode: String!` | Replaces the legacy `recordCode`; required across all ranks. |
| `Specimen` | `specimenCode: String!` | Museum catalogue number (e.g. `BTCINS0010620`). |
| `CollectionEvent` | `collectionCode: String!` | Curator-assigned identifier for the collecting event. |
| `Locality` | `localityCode: String!` | Replaces the legacy `locallityCode` (note the corrected spelling). |
| `Person` | `personCode: String!` | Replaces the legacy `shortName` (e.g. `noguera_fa`, `FAN`). |
| `Group` | `groupCode: String!` | Replaces the legacy `shortName` for groups. |
| `Organization` | `organizationCode: String!` | Institutional acronym / catalogue prefix (e.g. `IBUNAM`, `NHM`). |
| `Reference` | `referenceCode: String!` | Citation key (e.g. `noguera-2007`). New field. |

**Properties**:

- Required (`!`) on every top entity — every record has one.
- **Unique per label**: `(label, <entity>Code)` is a unique constraint.
  Different labels share the same string without collision
  (a `Specimen` called `XYZ` and a `Person` called `XYZ` are distinct
  namespaces).
- **Mutable by curators**. The surrogate ID is the immutable anchor for
  cross-record references; the researcher code is the human-facing
  label, which curators may renumber when they realise a mistake. A
  `Mutation.update<Entity>Code(id, newCode)` per entity covers this
  (admin or editor depending on the entity — to be decided per slice).
- **Filterable**: every entity filter (`SpecimenFilter`, `TaxonFilter`,
  etc.) gains a `code: StringFilter` operator. A `code: { eq: "..." }`
  lookup is the typical "find me record X" workflow from curators.
- **Searchable**: free-form curator-defined format. No regex, no length
  cap beyond a generous 256 chars. Validation is "non-empty" — anything
  more would constrain a curator's bookkeeping style.

**Non-top entities** (`Image`, `Determination`, `Note`, `Area`) do *not*
carry an `<entity>Code`. They are derived/event records or external
crosswalks (`Area` uses `scheme + code` for ISO mapping); they get their
human-facing identity from the entity they hang off.

**Indirection from the legacy data**: the ETL rename
(`recordCode → taxonCode`, `locallityCode → localityCode`,
`shortName → personCode/groupCode/organizationCode`) is a small DES-002
follow-up; the data is already loaded under the legacy names. Reference
records get a freshly-generated `referenceCode` during the re-migrate
(citation-key style: `<firstAuthorLastname>-<year>`, deduplicated).

#### Cross-crate schema composition (core ↔ subdiscipline extensions)

DES-001 §3 mandates a one-way dependency: `bms-entomology` depends on
`bms-core`, **never the reverse**. The GraphQL schema must encode the same
boundary — otherwise a hypothetical second subdiscipline crate (say a future
`bms-botany`) would have to either fork the schema or smash its types into the
core surface.

The naive shape `type Species { specimens: SpecimenConnection! }` breaks this:
`Specimen` is an entomology entity, so a core `Species` field returning it
forces `bms-core` to know about entomology. **We don't write the schema that
way.**

**The pattern**: core types expose a single `<discipline>: <DisciplineExt>!`
field per subdiscipline that adds traversals from that perspective. The
extension type is defined in the subdiscipline crate; the field linking it to
the core type is added via async-graphql's `#[ComplexObject]` from the
subdiscipline crate. Core itself never names a subdiscipline type.

```graphql
# in bms-core's schema fragment
type Species implements Node {
  id: ID!
  scientificName: String!
  rank: TaxonRank!
  # ... only core fields and core relationships ...
  images: ImageConnection!          # OK — :Image is core (any taxon can be depicted)
  determinations: DeterminationConnection!  # OK — :Determination is core
  # NO field returns a subdiscipline type here.
}

# in bms-entomology's schema fragment
type SpeciesEntomologyExt {
  specimens(first: Int = 20, after: String): SpecimenConnection!
  collectionEvents(first: Int = 20, after: String): CollectionEventConnection!
  localities(first: Int = 20, after: String): LocalityConnection!
}

# the bridge — also lives in bms-entomology, via #[ComplexObject] impl Species { ... }
extend type Species {
  entomology: SpeciesEntomologyExt!
}
```

Clients write `species(id: …) { scientificName, entomology { specimens { … } } }`.
The namespace hop is **explicit at the query layer**, which mirrors the
architectural boundary at the code layer.

**Rust implementation pattern** (async-graphql):

```rust
// crates/core/src/api/species.rs
#[derive(SimpleObject)]
#[graphql(complex)]              // ← opens the door for cross-crate ComplexObject impls
pub struct Species {
    pub id: ID,
    pub scientific_name: String,
    // ... core fields ...
}

#[ComplexObject]                 // core-side complex resolvers (still core-only types)
impl Species {
    async fn images(&self, ctx: &Context<'_>, ...) -> Result<ImageConnection> { ... }
}

// crates/entomology/src/api/species_ext.rs
use bms_core::api::Species;      // one-way dep: entomology may import core

#[ComplexObject]                 // entomology-side extension on the core type
impl Species {
    async fn entomology(&self) -> SpeciesEntomologyExt {
        SpeciesEntomologyExt { species_id: self.id.clone() }
    }
}

#[derive(SimpleObject)]
pub struct SpeciesEntomologyExt {
    species_id: ID,              // carried through; resolvers use it to load
}

#[ComplexObject]
impl SpeciesEntomologyExt {
    async fn specimens(&self, ctx: &Context<'_>, ...) -> Result<SpecimenConnection> { ... }
}
```

This is the **only** cross-crate hook the schema uses. Adding a future
discipline (e.g. botany) requires no changes to the core schema or to
existing subdiscipline schemas — botany adds its own
`Species.botany: SpeciesBotanyExt!` and ships independently.

**Naming convention**:
- Namespace field on the core type: lower-case discipline name
  (`entomology`, `botany`, `mycology`).
- Extension type name: `<CoreType><Discipline>Ext`
  (`SpeciesEntomologyExt`, `TaxonEntomologyExt`, …).
- The extension type is always `!` (non-null) on the core type — the
  namespace exists even when its collections are empty.

**When does a relationship belong on the core type vs the extension?**

Rule of thumb: if the related entity is core (`Image`, `Determination`,
`Person`, `Reference`, `Area`), the relationship lives on the core type
directly. If the related entity is namespaced (`Specimen`, `CollectionEvent`,
`Locality`, `Note`), the relationship lives behind the discipline namespace.
This mirrors the `:Label:Entomology` vs `:Label` split in DES-002.

#### Cross-crate composition for the Query and Mutation roots

The pattern above (`#[ComplexObject]`) extends *typed objects*. The
**Query** and **Mutation** roots compose differently — via async-graphql's
`MergedObject`. Each crate exposes its own root fragment; the app crate
merges them. Neither side uses `extend type Query` in the schema and neither
references the other crate's types in its own root.

This is what guarantees that each subdiscipline owns its own top-level
entity queries. If `bms-entomology` defines `Query.specimenList(...)`, the
listing exists when entomology is part of the build — no surgery needed on
`bms-core` to "make room" for it.

```rust
// crates/core/src/api/query.rs
#[derive(MergedObject, Default)]
pub struct CoreQuery(SpeciesQuery, PersonQuery, OrganizationQuery, ReferenceQuery);

#[derive(Default)]
pub struct SpeciesQuery;
#[Object]
impl SpeciesQuery {
    async fn species(&self, id: ID) -> Result<Option<Species>> { ... }
    async fn species_list(&self, filter: Option<SpeciesFilter>, /* ... */) -> Result<SpeciesConnection> { ... }
}

// crates/entomology/src/api/query.rs
#[derive(MergedObject, Default)]
pub struct EntomologyQuery(SpecimenQuery, CollectionEventQuery, LocalityQuery);

#[derive(Default)]
pub struct SpecimenQuery;
#[Object]
impl SpecimenQuery {
    async fn specimen(&self, id: ID) -> Result<Option<Specimen>> { ... }
    async fn specimen_list(&self, filter: Option<SpecimenFilter>, /* ... */) -> Result<SpecimenConnection> { ... }
}

// crates/app/src/api/mod.rs — the only place that knows about both
#[derive(MergedObject, Default)]
pub struct Query(CoreQuery, EntomologyQuery);
```

**Mutation** root composes the same way (`CoreMutation`,
`EntomologyMutation`, `Mutation(CoreMutation, EntomologyMutation)`).

**Two patterns, two purposes**:

| Goal | Mechanism |
|---|---|
| Extend a typed object across crates (`Species.entomology`) | `#[ComplexObject]` on a `#[graphql(complex)]`-flagged core type, defined in the subdiscipline crate that imports the core type |
| Compose the Query / Mutation roots across crates (`Query.specimenList` lives in entomology, `Query.species` in core) | `MergedObject` derives; the app crate merges everything into the root |

The two never overlap. Subdiscipline top-level queries (`specimenList`,
`localityList`, `collectionEventList`) are *not* hidden behind
`Query.entomology { ... }` — that pattern is only for *nested* traversals on
typed objects. Top-level entity queries are first-class, just composed from
the subdiscipline crate.

**Conflict policy**: if two crates accidentally define the same root field
name (`Query.species` in both core and entomology), the build fails at
`MergedObject` compile time. Each crate's top-level surface is namespaced by
the entity, not by the discipline, so collisions are unlikely in practice
(`Query.specimen` only makes sense in entomology).

**Toggling a discipline on/off**: composition happens at startup. When a
discipline is compiled-out (`--no-default-features`) or runtime-disabled
(`BMS_DISCIPLINES_DISABLED=entomology`), its `MergedObject` fragments do not
get added to the root and its `#[ComplexObject]` extensions on core types do
not get registered. The schema served at `/graphql` reflects only the
enabled set. UIs discover what's available via the `Query.capabilities`
endpoint — see **[DES-005 — Discipline Modules](DES-005-discipline-modules.md)**
for the full module-lifecycle design (compile-time + runtime layers, module
registry pattern, capabilities contract, admin-UI integration).

### 3. Pagination — Relay-style cursor connections

All list-returning fields use the Relay connection pattern:

```graphql
type SpeciesConnection {
  edges: [SpeciesEdge!]!
  pageInfo: PageInfo!
  totalCount: Int  # nullable — omit on big lists for performance
}

type SpeciesEdge {
  node: Species!
  cursor: String!
}

type PageInfo {
  hasNextPage: Boolean!
  hasPreviousPage: Boolean!
  startCursor: String
  endCursor: String
}
```

Arguments: `first: Int = 20, after: String, last: Int, before: String`.

- **Default page size**: 20. **Max**: 100. Requests above the max return a
  GraphQL error with code `PAGE_SIZE_EXCEEDED`.
- **Cursor encoding**: opaque base64 of a struct
  `{ ulid: <surrogate-id>, sort_keys: [<value>, ...], filter_hash: u64 }`.
  The `filter_hash` lets us detect when a client paginates a result set whose
  underlying filter has changed mid-walk — we return
  `errors.extensions.code: CURSOR_FILTER_MISMATCH` rather than producing a
  silently-wrong page.
- **Bidirectional pagination** is supported (Relay spec) but optional —
  individual fields may only implement forward (`first`/`after`).
- **`totalCount`**: present on small / curator-facing lists (species, organisations);
  omitted (or set to `null`) on large lists (specimens, identifications) where the
  count query would scan the whole result set.

### 4. Filtering — typed input objects per entity

Each list field accepts a per-entity filter input. Composition via `AND`/`OR`.
No string DSL; every operator is a typed field. This keeps the surface
machine-checkable and the resolver code mechanical.

```graphql
input SpeciesFilter {
  # leaf operators
  scientificName:        StringFilter
  rank:                  RankFilter
  status:                StatusFilter
  hasImages:             Boolean
  collectedInArea:       AreaRef    # ISO code or AreaId
  collectedBetween:      DateRange

  # composition
  AND: [SpeciesFilter!]
  OR:  [SpeciesFilter!]
  NOT: SpeciesFilter
}

# StringFilter — case-INSENSITIVE by default on every operator.
# (Cypher: `toLower(prop) = toLower($value)`, etc.)
# The few fields where case matters — researcher codes, ISO codes — are
# matched on dedicated, indexed `<entity>Code` fields whose lookups are
# exact equality against a known canonical form.
input StringFilter {
  eq:         String                # case-insensitive equality
  ne:         String                # case-insensitive inequality
  in:         [String!]             # case-insensitive set membership
  contains:   String                # case-insensitive substring match
  startsWith: String                # case-insensitive prefix
  isNull:     Boolean               # true → field IS NULL or '';  false → field IS NOT NULL AND <> ''
}

input IntFilter {
  eq:     Int
  ne:     Int
  in:     [Int!]
  lt:     Int
  lte:    Int
  gt:     Int
  gte:    Int
  isNull: Boolean
}

input FloatFilter {
  eq:     Float
  ne:     Float
  in:     [Float!]
  lt:     Float
  lte:    Float
  gt:     Float
  gte:    Float
  isNull: Boolean
}

# DateRange — inclusive on both ends. Both fields nullable, so callers can
# express open-ended ranges:
#   { from: "2020-01-01", to: "2020-12-31" }   ↔  collected in 2020
#   { to: "1979-12-31" }                       ↔  collected before 1980
#   { from: "2020-01-01" }                     ↔  collected since 2020
input DateRange {
  from: Date     # inclusive lower bound; null = no lower bound
  to:   Date     # inclusive upper bound; null = no upper bound
}
```

Conventions:

- Per-type input lives next to the type's schema fragment in its crate.
- All leaf-operator inputs are *nullable* (omitted = no filter).
- `AND`/`OR` empty arrays are an error (`extensions.code: EMPTY_COMPOSITION`).
- Filter inputs are *additive*: new operators may be added; existing ones may
  not be removed (`@deprecated` first).
- Filter primitives (`StringFilter`, `IntFilter`, `FloatFilter`, `DateRange`)
  live in `bms-core` and are shared across crates — subdiscipline filters
  reuse them rather than defining their own.

### 5. Sorting — typed sort objects, multi-key allowed

```graphql
enum SortDirection { ASC DESC }
enum SpeciesSortField { TAXON_CODE SCIENTIFIC_NAME RANK CREATED_AT UPDATED_AT }
input SpeciesSort { field: SpeciesSortField!, direction: SortDirection! = ASC }
```

The list field accepts `orderBy: [<Type>Sort!]`. Multiple keys are allowed and
applied left-to-right. Cursor encoding (§3) captures the sort key values so
pagination is stable across direction changes within a request.

#### Deterministic tail

Every `orderBy` has an implicit final tiebreaker on the `id` field
(`ASC`). This is required for cursor pagination correctness — if the
primary key has ties, the database doesn't guarantee a stable order
between equal rows, and the cursor would point to an ambiguous position.
Type-prefixed `id` per §2 is still one field; the implicit appended
tiebreaker is `{field: ID, direction: ASC}` for every type.

The implicit `id` tail is added automatically by the resolver — callers
don't need to (and can't) include it. Authoring `orderBy: []` (empty
array) is *not* an error; it means "use only the implicit `id` tail."

#### Default orderBy per top entity

Every list field has a default `orderBy` applied when the caller omits
the argument entirely. Defaults are picked to match the curator workflow
that the list serves most often:

| List field | Default order |
|---|---|
| `speciesList`            | `taxonCode ASC`, then `id ASC` |
| `speciesList` *(when filtered by ancestor)* | same — caller can override with `SCIENTIFIC_NAME` for the public catalogue |
| `personList`             | `lastName ASC`, `firstName ASC`, `id ASC` |
| `organizationList`       | `organizationCode ASC`, `id ASC` |
| `referenceList`          | `year DESC`, `referenceCode ASC`, `id ASC` |
| `imageList`              | `createdAt DESC`, `id ASC` |
| `specimenList`           | `specimenCode ASC`, `id ASC` |
| `collectionEventList`    | `dateCollected DESC`, `id ASC` (newest first) |
| `localityList`           | `country ASC`, `stateProvince ASC`, `localityCode ASC`, `id ASC` |
| `userList` *(admin)*     | `displayName ASC`, `id ASC` |

Each type's owning crate documents its default in the `#[Object]` impl,
and the resolver applies it when `orderBy` is null.

#### Sort traversal — single outgoing edge maximum

Sort fields may reference **at most one outgoing edge** from the listed
entity. So:

- ✅ `specimenList` sorted by `DATE_COLLECTED` (reaches `Specimen.collectionEvent.dateCollected` — one hop)
- ✅ `collectionEventList` sorted by `LOCALITY_NAME` (one hop to `Locality.name`)
- ✅ `localityList` sorted by `STATE_PROVINCE` (own property — zero hops)
- ❌ `specimenList` sorted by "locality state of collecting event" (two hops)
- ❌ `personList` sorted by "country of the organization where this person's most recent specimen was deposited" (three hops)

The one-hop rule keeps the underlying Cypher tractable (single `OPTIONAL
MATCH` join, single index lookup). Multi-hop sorts are almost always
either an aggregate in disguise or a use case better served by a
purpose-built list field.

#### What is *not* a sort field — aggregates

Aggregate-derived sort fields (`SPECIMEN_COUNT`, `IMAGE_COUNT`,
`DETERMINATION_COUNT`, etc.) are **excluded from v1**. The cost — a
`COUNT(*)` subquery per row — collides hard with the cursor-pagination
model (the cursor encodes a sort-key value; an aggregate is not a
stable value).

When a real use case for these appears, the path is **denormalised
counters maintained at the mutation layer**: e.g. `:Species.specimenCount`
incremented/decremented on every specimen mutation. That makes the
field cheap to sort by and the cursor encoding straightforward. Defer
until the workflow exists.

### 6. Errors — HTTP-status waterfall, machine-readable codes

Errors travel through three layers. Each layer adds specificity that the
layer above can't carry. Clients react to whichever layer matches the
decision they need to make.

| Layer | Cardinality | Drives | Example |
|---|---|---|---|
| **HTTP status** | ~14 useful values | proxy/CDN behaviour, monitoring counters, broad client retry policy | `409 Conflict` |
| **`extensions.code`** | ~30 over time | UI specifics — which form field, which message, which translation | `CODE_ALREADY_TAKEN` |
| **`extensions.details`** | per-code structured payload | the actual data the UI needs to render the response | `{ field: "taxonCode", conflictingId: "..." }` |
| **`extensions.requestId`** | one per request | operability handoff — paste-from-screen → grep-the-logs | `01KS7Q4F8RYT2Z3M9P5VHX1WCK` |

HTTP carries 80% of the decision-making (retry, redirect, generic toast).
Codes carry the 20% the UI specifically renders. Together they avoid
reinventing semantics HTTP already encodes.

#### HTTP status policy (GraphQL)

GraphQL's `errors[]` array exists because one request can multiplex many
root fields with mixed outcomes — a single HTTP status can't describe
"two succeeded, one failed." We honour that for the mixed case and
override for the unambiguous case:

| Request shape | HTTP status |
|---|---|
| All root fields resolved → `data` populated, no `errors` | `200 OK` |
| Single root field, failed with one error | **HTTP status from that code** (`404`, `409`, `422`, …) — see §18 |
| Operation-level failure (`UNAUTHORIZED`, `RATE_LIMITED`, `DEPTH_LIMIT_EXCEEDED`, etc.) — no resolver ran | the code's mapped status (`401`, `429`, `400`) |
| Multiple root fields, *some* succeeded, *some* failed | `200` — partial `data` + `errors[]`; client inspects per `path` |
| Protocol failure: malformed JSON, missing `Content-Type`, etc. | `400` |
| Server crashed / unhandled panic | `500` (body redacted — see below) |

Single-field requests (the typical UI screen — one list, one detail
view, one mutation) always land on the unambiguous branch. The
mixed-outcome 200 case only fires for deliberately-multiplexed queries
(e.g. an app-shell sidebar fetching `me` + `capabilities` + a current-entity
detail in one round trip), which already had to inspect per-field
outcomes anyway.

#### Error envelope (GraphQL)

Every entry in `errors[]` carries:

```json
{
  "message": "<human-readable, English; do not parse>",
  "path":    ["<dot-or-index path into the data tree>"],
  "extensions": {
    "code":      "MACHINE_READABLE_CODE",
    "requestId": "01KS7Q4F8RYT2Z3M9P5VHX1WCK",
    "details":   { "...": "optional, per-code structured payload" }
  }
}
```

- `extensions` is the GraphQL spec's official escape hatch for non-standard
  metadata — that's why it isn't a top-level key. Every GraphQL client
  (Apollo, Relay, urql, async-graphql) reads from it natively.
- `code` is SCREAMING_SNAKE_CASE, a stable contract (think
  [Stripe-style](https://stripe.com/docs/error-codes)). The registry is
  in §18; the canonical source lives in `crates/core/src/api/error_codes.rs`.
- `requestId` mirrors the `X-Request-Id` response header (§9). Including
  it inside the error body means curators can paste the visible message
  into Slack/email and ops can grep logs immediately — no need to dig
  into response headers.
- `details` is **structured payload, not display copy**. UI renders its
  own localised text from a translation table keyed on `code` + the
  semantic fields inside `details` (`field`, `rule`, `minLength`, etc.).
- No `category` field — HTTP status already carries that role.

#### `INTERNAL` redaction policy

When an unhandled error escapes a resolver (Cypher syntax bug, panic,
unexpected `None` unwrap), the response carries **only**:

```json
{
  "errors": [{
    "message": "Internal server error. Please contact the administrator with reference ID 01KS7QA4HVYM2K8WJP5NQRCDEZ.",
    "extensions": { "code": "INTERNAL", "requestId": "01KS7QA4HVYM2K8WJP5NQRCDEZ" }
  }]
}
```

The original Rust error's `Display` / `Debug` is never serialised to the
response — those strings can leak DB schema, file paths, env-var values,
and occasionally secrets. The full error is emitted to the structured
log with `request_id` so ops can recover it from the trace.

Same applies to REST 500s — body is the same redacted form, just
wrapped in RFC 7807 shape.

#### REST errors

REST endpoints use [RFC 7807 Problem Details](https://datatracker.ietf.org/doc/html/rfc7807),
`Content-Type: application/problem+json`. HTTP status is native (REST
doesn't have GraphQL's multiplex problem):

```json
{
  "type":      "https://bms.linbos.net/problems/image-not-found",
  "title":     "Image not found",
  "status":    404,
  "detail":    "No image with id image_01KS... exists in the catalogue.",
  "requestId": "01KS7QBR6P3KYHVJMTNW8XCBFW",
  "imageId":   "image_01KS241G7JBVHTNJ98K9PWQX4K"
}
```

`requestId` mirrors the GraphQL envelope's field for the same reason.

### 7. Transactions

Read traffic dominates by orders of magnitude — the design optimises for that.

- **Reads**: implicit read-only transaction per Cypher call.
  `neo4rs` handles this. Resolvers do not open explicit read transactions;
  the dataloader pattern (§8) batches reads naturally.
- **Writes**: each top-level GraphQL mutation runs inside **one explicit
  transaction**, opened by the resolver, committed if the mutation function
  returns `Ok`, rolled back on `Err` or panic.
- **No cross-mutation atomicity in v1.** A client wishing to perform multiple
  related writes performs them as separate mutations and is responsible for
  reconciliation if a step fails. Document an `idempotencyKey: String` input on
  every mutation that creates entities so retries are safe.
- **REST writes** (`POST /v1/media`) use the same per-request transaction model
  for the graph projection step that follows the bytes upload.

The repository layer (DES-001 §5) takes an injected `Txn` handle on writes;
the resolver opens the transaction and threads it through. We do not use a
global transaction context — explicit is better than implicit at the
mutation boundary.

### 8. N+1 mitigation — DataLoader per edge

`async-graphql` ships a DataLoader. We use one loader per edge type the
resolvers traverse. Loaders are constructed per request and live in the request
context, then discarded when the request ends — no cross-request cache, no
stale-while-revalidate.

#### Naming + return shape

Three patterns, one per relationship topology:

| Pattern | Naming convention | Returns | Example |
|---|---|---|---|
| **Forward** (1 → 1, follow a FK) | `<Target>By<EdgeName>Id` | `Result<Option<Target>>` | `TaxonByDeterminationId`, `LocalityByCollectionEventId` |
| **Reverse** (1 → N, reverse a FK) | `<Targets>By<Source>Id` (plural target) | `Result<Vec<Target>>` | `SpecimensByCollectionEventId`, `ImagesByTaxonId` |
| **Via-event** (mediated by an event node) | `<Targets>By<Source>Via<Event>` | `Result<Vec<Target>>` | `TaxaBySpecimenViaDetermination` |

`Result<Option<T>>` vs `Result<Vec<T>>` mirrors the GraphQL field shape
(`Taxon` vs `[Taxon!]!`) — no surprises at the resolver boundary.

```rust
// Forward loader — one specimen has one collection event.
struct CollectionEventBySpecimenIdLoader { db: Neo4jPool }
impl Loader<SpecimenId> for CollectionEventBySpecimenIdLoader {
    type Value = CollectionEvent;
    /* returns HashMap<SpecimenId, CollectionEvent>; missing keys = None */
}

// Reverse loader — one species has many specimens (unpaginated).
struct SpecimensByTaxonIdLoader { db: Neo4jPool }
impl Loader<TaxonId> for SpecimensByTaxonIdLoader {
    type Value = Vec<Specimen>;
}

// Via-event loader — a specimen's "current taxon" goes through the active Determination.
struct TaxonBySpecimenViaDeterminationLoader { db: Neo4jPool }
impl Loader<SpecimenId> for TaxonBySpecimenViaDeterminationLoader {
    type Value = Taxon;     // current determination only
}
```

Each loader batches distinct keys in one Cypher query
(`MATCH (t:Taxon) WHERE t.taxonId IN $ids`) and distributes results to
the calling resolvers.

#### Batch size cap

Batches are capped at **1000 ids per round-trip**. The loader splits
larger inputs into sequential sub-batches transparently — callers see
the same `load_one(key) → Future<Result<Value>>` surface; the
implementation iterates internally. The cap protects:

- Bolt protocol parameter size (large `IN` lists degrade past ~10k values)
- Neo4j's `IndexSeekByValues` plan (linear in the IN-list size)
- Adversarial query shapes (`referenceList(first:100) { citedBy(first:100) { specimens(first:100) { … } } }` — 100³ ids in one batch without a cap)

1000 was chosen as "comfortably under the soft limits, comfortably above
any realistic legitimate batch." Revisit if profiles show queries
sub-batching often.

#### Paginated children — boundary

The simple loader pattern works for **unconditional 1-to-1 or 1-to-N
edges**. Paginated children (e.g. `SpeciesEntomologyExt.specimens(first:
20, after: $c): SpecimenConnection!`) are query-shaped per call: every
parent wants a different page, with a different cursor. The "batch"
collapses to N separate queries.

v1 policy: **paginated children run their own Cypher, not a loader.**
N+1 fires if a query traverses paginated children across many parents
(`speciesList(first: 20) { entomology { specimens(first: 5) { … } } }`
→ ~20 separate specimen queries). The most realistic workflow that
hits this is the public catalogue's species-list-with-thumbnails view —
which can be addressed by a *non-paginated* loader returning the first
N images per species (a `LIMIT N` in the Cypher subquery, not a
cursor) without leaving the loader pattern.

Escalate to a custom batched paginated loader only if profiling shows
a real cost. Custom paginated loaders are non-trivial — defer until
needed.

#### Cross-discipline visibility

Loaders defined in `bms-core` are part of its public API (`pub`, not
`pub(crate)`). `bms-entomology` resolvers routinely call
`TaxonByIdLoader`, `ImagesByTaxonId`, `CollectorsByCollectionEventId`,
etc. The dependency direction (DES-001 §3, DES-004 §2) means core
cannot reciprocate — core resolvers must not import discipline
loaders.

#### Convention

A resolver that returns a child entity through a non-paginated edge
**always uses the loader, never inline Cypher**. PR-review checklist
item. The exceptions documented above (paginated children, top-level
list queries with filter+sort+pagination) use their own Cypher and are
named differently (`Repository::list_<entity>(filter, sort, page)`) to
make the distinction obvious at the call site.

### 9. Observability — OpenTelemetry across traces, metrics, logs

**OpenTelemetry is the single source of truth** for all three signals. The
service is instrumented once with the OTel SDK and emits via OTLP to an OTel
Collector deployed alongside (topology in Open Question 5). A Prometheus pull
endpoint is mounted in parallel for ops who prefer scrape-based collection —
both pipelines see the same metrics from the same SDK instruments.

#### Crate stack

| Concern | Crate | Notes |
|---|---|---|
| Core SDK | `opentelemetry` + `opentelemetry_sdk` | Stable Rust API |
| OTLP exporter | `opentelemetry-otlp` | gRPC default, HTTP/protobuf fallback |
| Tracing bridge | `tracing-opentelemetry` | `tracing` spans → OTel traces |
| Logs appender | `opentelemetry-appender-tracing` | `tracing` events → OTel logs |
| Prometheus pull | `opentelemetry-prometheus` | Mounts at `/metrics`, same SDK |
| HTTP semantic conventions | `opentelemetry-semantic-conventions` | OTel 1.23+ HTTP attribute names |

#### Configuration

Honour the **standard OTel environment variables** verbatim — anyone who has
deployed OTel before will recognise the knobs:

| Variable | Default | Purpose |
|---|---|---|
| `OTEL_SDK_DISABLED` | `false` | Set to `true` to fully disable the SDK (useful for `cargo test`) |
| `OTEL_SERVICE_NAME` | `bms-api` | Reported in every signal |
| `OTEL_SERVICE_VERSION` | `<crate version>` | Read from `CARGO_PKG_VERSION` at build |
| `OTEL_RESOURCE_ATTRIBUTES` | — | Extra resource attrs, e.g. `deployment.environment=prod,service.instance.id=<uuid>` |
| `OTEL_EXPORTER_OTLP_ENDPOINT` | unset | When unset, **OTLP exporter is disabled** (in-process spans/metrics still recorded for the Prometheus endpoint). When set, all three signals export there. |
| `OTEL_EXPORTER_OTLP_PROTOCOL` | `grpc` | `grpc` or `http/protobuf` |
| `OTEL_EXPORTER_OTLP_HEADERS` | — | e.g. auth tokens for hosted Collectors |
| `OTEL_TRACES_SAMPLER` | `parentbased_always_on` | Per OTel spec; defer real sampling to the Collector |
| `OTEL_METRIC_EXPORT_INTERVAL` | `60000` (ms) | OTLP push cadence |
| `OTEL_LOG_LEVEL` | `info` | Application log level for the **stdout** sink (dev / Docker / kubectl logs) |
| `BMS_OTEL_LOG_LEVEL` | `info` | Independent threshold for the **OTLP logs sink**. Set to `warn` in production to keep paid log volume down without losing local debug output |
| `BMS_PROMETHEUS_ENABLED` | `true` | Local toggle for the `/metrics` pull endpoint |
| `BMS_OTEL_FAIL_ON_INIT_ERROR` | `true` | If SDK initialisation fails at startup (Collector unreachable, malformed env), exit with non-zero. Set `false` only when degraded boot is preferable (rare). Runtime SDK errors never bring down the API — those queue + drop. |
| `BMS_GRAPHQL_ALLOW_ANONYMOUS_QUERIES` | `false` (production), `true` (dev) | When false, rejects requests without an `operationName` with `OPERATION_NAME_REQUIRED`. Defence against operation-name cardinality attacks (§9 Metrics). |

#### Traces

- **One root span per HTTP request**, child spans per resolver and per Cypher /
  S3 call. The middleware extracts the W3C `traceparent` / `tracestate` headers
  if present (upstream context) and injects them into outgoing Neo4j metadata
  where the bolt driver supports it.
- **Span attributes follow OTel HTTP semantic conventions (1.23+)**:
  | Attribute | Notes |
  |---|---|
  | `http.request.method` | `GET`, `POST`, … |
  | `http.response.status_code` | Set on response |
  | `url.path` | Route template, not raw path (so `/v1/media/{imageId}/{size}` not the substituted version) |
  | `url.scheme` | `https` |
  | `server.address`, `server.port` | From request |
  | `network.protocol.name` | `http` |
  | `user_agent.original` | Client header |
- **BMS-domain attributes** (custom, namespaced under `bms.*`):
  `bms.request_id` (ULID, mirrored in the `X-Request-Id` response header),
  `bms.auth.subject` (JWT `sub` claim — opaque identifier, not PII),
  `bms.graphql.operation_name`, `bms.graphql.operation_kind` (`query`/`mutation`).
- **Cypher / database spans** follow OTel DB conventions:
  `db.system = "neo4j"`, `db.statement` (truncated to 1KB),
  `db.operation` (verb extracted heuristically — `MATCH`, `MERGE`, …),
  `bms.cypher.batch_size` (for dataloader calls).
- **Sampling**: the application is configured as `parentbased_always_on` so
  100% of traces leave the service. The OTel Collector applies tail-based
  sampling (errors + slow requests sampled at 100%, healthy fast requests
  sampled at low rates). This keeps the sampling policy versionable in the
  Collector config without redeploying the API.

#### Metrics — dual export, single instrument set

The SDK is the source of truth. Instruments are created once on the global
meter and exported via both the OTLP pipeline (push) and a Prometheus
exporter mounted at `/metrics` (pull). Ops can scrape directly even if the
Collector is unavailable.

Default instruments (each row's `Attributes` column documents the
bounded label cardinality — anything not listed is **not** allowed as a
label):

| Name | Type | Bounded attributes (max cardinality each) | Purpose |
|---|---|---|---|
| `http.server.request.duration` | Histogram (seconds, default latency buckets) | `http.request.method` (~7), `http.response.status_code` (~14), `http.route` (~30 — route templates only, not raw paths) | OTel-conventional request latency |
| `http.server.active_requests` | UpDownCounter | `http.request.method` (~7), `http.route` (~30) | In-flight requests |
| `bms.graphql.resolver.duration` | Histogram (seconds, default latency buckets) | `graphql.type` (~10), `graphql.field` (~top-50 + `"other"`), `graphql.operation_name` (~top-30 + `"other"`) | Per-resolver latency. See "Operation-name cardinality" below. |
| `bms.cypher.query.duration` | Histogram (seconds, default latency buckets) | `db.operation` (~6 — `MATCH`/`MERGE`/`CREATE`/...), `bms.cypher.label` (~12 entity labels) | Per-query-shape latency |
| `bms.cypher.dataloader.batch_size` | Histogram (custom buckets: `1, 5, 10, 25, 50, 100, 250, 500, 1000`) | `bms.loader.name` (~40 — closed set of compiled-in loader struct names) | N+1-mitigation effectiveness |
| `bms.media.presigns_total` | Counter | `size` (4 enum: `THUMB`/`MEDIUM`/`LARGE`/`ORIGINAL`), `outcome` (3 enum: `ok`/`not_found`/`failed`) | Media presign volume |
| `bms.auth.failures_total` | Counter | `provider_id` (~5), `reason` (~8 enum) | Authentication failures (DES-006) |

Worst-case combined cardinality: ~5k series across all instruments —
Prometheus-safe by ~2 orders of magnitude. Adding a new instrument to
this table requires PR review for label-set bounds.

OTel-native instrument names use dots (`bms.graphql.resolver.duration`); the
Prometheus exporter automatically translates these to underscores
(`bms_graphql_resolver_duration_seconds`). No double registry.

**Operation-name cardinality** — `graphql.operation_name` comes from
the client. An anonymous query (`query { ... }` with no name) or a
synthetic name (`query random_${uuid} { ... }`) would unbound the label
cardinality. Two defences:

1. **Reject anonymous queries** in production. `BMS_GRAPHQL_ALLOW_ANONYMOUS_QUERIES=false` (the default) returns `OPERATION_NAME_REQUIRED` (400). Dev keeps `true` so curl/GraphiQL play nicely.
2. **Top-N + "other" bucketing** on the metric label. A request-counter sidecar tracks the top 30 operation names by frequency in a sliding window; the metric label uses the operation name iff it's in the top-N set, otherwise the literal `"other"`. Same trick is applied to `graphql.field` for resolver duration.

**Histogram bucket boundaries** — most histograms use OTel's default
latency buckets (~5ms to ~30s, base-2-ish). The `bms.cypher.dataloader.batch_size`
histogram is a *count*, not a latency, and needs different bounds:
`1, 5, 10, 25, 50, 100, 250, 500, 1000`. Configure via
`HistogramAggregationBuilder::with_boundaries(...)` at instrument
construction. Forgetting to override produces a histogram where every
batch size lands in the same bucket — useless for tuning the loader.

#### Logs

`tracing` events are bridged to the OTel logs signal via
`opentelemetry-appender-tracing`. Each emitted log line is automatically
attached to the active span context (trace + span IDs propagate into the log
record), so traces and logs can be joined in any OTel-aware backend.

Two sinks in parallel, with **independent level thresholds** so each
pipeline can be tuned without affecting the other:

1. **stdout** — JSON formatter (`tracing-subscriber`'s `fmt::json()`),
   level controlled by `OTEL_LOG_LEVEL` (default `info`). Always on;
   survives when the Collector is unreachable; works with `docker logs`
   / `kubectl logs` for tier-1 triage.
2. **OTLP** — `opentelemetry-appender-tracing` layer, level controlled
   by `BMS_OTEL_LOG_LEVEL` (default `info`, settable to `warn` for
   production noise reduction). Ships structured records to the
   Collector with full attributes (no string reformatting). Disabled
   when `OTEL_EXPORTER_OTLP_ENDPOINT` is unset.

Two levers, not one. Common production setup: stdout=`info` (full
visibility in `kubectl logs`), OTLP=`warn` (keep paid log volume
manageable for the hosted backend). Common dev setup: stdout=`debug`,
OTLP disabled.

#### What `tracing-opentelemetry` integration looks like at the call site

Application code stays vanilla `tracing` — no OTel imports leak into business
logic. Example resolver:

```rust
#[tracing::instrument(skip(ctx), fields(bms.taxon_id = %id))]
async fn species(ctx: &Context<'_>, id: ID) -> Result<Option<Species>> {
    let loader = ctx.data_unchecked::<DataLoader<TaxonByIdLoader>>();
    loader.load_one(id.into()).await.map_err(Into::into)
}
```

The `#[instrument]` macro creates a `tracing` span; the global
`tracing-opentelemetry` layer converts it into an OTel span; the SDK exports it
via OTLP. The resolver author writes idiomatic `tracing` and gets distributed
tracing for free.

#### Loader spans — request-root level, batched

DataLoader's batched `load(&[keys])` (§8) runs in the loader's task
context, not under any single calling resolver. The span policy:

- **Every loader's `load` method is annotated `#[tracing::instrument]`**
  with `bms.loader.name`, `bms.cypher.batch_size`, and `db.system =
  "neo4j"` attributes.
- The resulting OTel span attaches as a **child of the request root**
  (the only common ancestor of all calling resolvers), not under any
  one of them. The 20 waiting resolvers and the single batched load
  appear as siblings in the trace.
- This loses the explicit "resolver R was waiting on batched load L"
  arrow. Deferred — when a real debugging need surfaces, the standard
  OTel mechanism is **Span Links** (`Span::add_link(...)` on each
  calling resolver pointing at the batched load span). Opt in then.

In practice the missing arrow rarely matters: the questions you ask of
a trace (root duration, slowest child, batch size, fired-too-often)
all read off the existing tree.

#### Sampling cost — current default, future path

`parentbased_always_on` sends 100% of spans to the Collector and lets
the Collector decide what to keep. Elegant for v1: sampling policy
lives in versionable Collector config, no app redeploy to tune.

For deployments that route to a usage-billed OTLP backend (Honeycomb,
Datadog OTel ingest, Grafana Cloud), 100% upstream volume becomes the
cost driver. The forward path is `parentbased_traceidratio` with a
deployment-tunable ratio (`OTEL_TRACES_SAMPLER_ARG`), bypassed (always
1.0) for error responses via a `RuleBased` sampler shim. Not in v1.

#### SDK initialisation failure

If `opentelemetry_sdk` initialisation panics or returns an error at
startup (Collector unreachable, malformed `OTEL_EXPORTER_OTLP_ENDPOINT`,
missing required env), the policy is **fail fast**: the process exits
with non-zero. Deploy fails; operator notices.

Set `BMS_OTEL_FAIL_ON_INIT_ERROR=false` only when degraded boot is
preferable to a deploy failure (rare — typically a one-off recovery
flag).

**Runtime failures never bring down the API.** A mid-flight Collector
outage causes the OTLP exporter to queue and eventually drop spans;
the application keeps serving traffic. This asymmetry — strict at
startup, lenient at runtime — gives operators a clear "fix it before
prod" signal in CI/staging without coupling availability to telemetry.

#### Privacy + cost controls

- **No PII in attributes.** `bms.auth.subject` is the opaque OIDC `sub` claim,
  not an email. Filter rules in the Collector strip any accidental email-like
  patterns from log records as a backstop.
- **Cardinality caps.** Per-instrument label bounds are documented in
  the metrics table above (§9 Metrics). PR review enforces: every new
  label must appear in that table; free-form fields (e.g.
  `db.statement`, user-supplied filter strings) never appear on metric
  labels — only on spans/logs.
- **Body redaction.** GraphQL request bodies are *not* recorded on spans by
  default (variables may carry user-private filter values). Enable via
  `BMS_TRACE_GRAPHQL_VARIABLES=true` in dev only.

### 10. Rate limiting

**Out of scope for v1.** The three concerns rate limiting typically
defends are already addressed elsewhere or inapplicable at current
scale:

| Concern | Defence | Owner |
|---|---|---|
| Password brute-force | Per-credential exponential lockout | [DES-006 §"Lockout"](DES-006-identity-providers.md) |
| Adversarial GraphQL query cost | Depth + complexity limits | §12 |
| Public anonymous flooding | Inapplicable in v1 — JWT required on every endpoint except `/health`, `/readyz`, `/metrics`, `Query.capabilities` | DES-004 §14, DES-006 |

**Revisit when** any of these changes:

- The catalogue exposes anonymous-read endpoints to the public (typical
  "public catalogue" launch). At that point a single Tower middleware
  on the anonymous routes — `tower-governor`, IP-keyed, ~60/min — is
  the natural addition.
- We observe a real incident from an authenticated client looping
  (a misbehaving ETL or curator tool). Likely fixed at the source faster
  than middleware would catch it.
- An upstream gateway (Caddy / ALB / Cloudflare) starts emitting `429`
  responses we want to surface uniformly. In that case the `RATE_LIMITED`
  code in §18 covers passthrough handling.

No middleware shipped in v1.

### 11. Caching

**Out of scope for v1.** The catalogue is ~4k species / 20k specimens
/ 7k events — small enough that Neo4j's page cache plus the OS file
cache cover read-heavy traffic without a separate caching layer.
Adding HTTP caching, Varnish, or a Redis read-through cache now would
obscure the actual read-latency profile we'd need to measure before
deciding what (if anything) is worth caching.

**Headers**: GraphQL responses set `Cache-Control: no-store`. Media
presigned redirects forward S3's `Cache-Control: private, max-age=3600`
(matches the presign TTL).

**Revisit when** profiling shows a real cost — typically a public
read endpoint with high traffic, or a heavy aggregate that resists
denormalisation. Until then, no cache.

### 12. GraphQL depth and complexity limits

Two separate guards, doing different jobs:

- **Max depth: 15** — the **bug-catcher**. GraphQL depth counts every
  nested field, including the Relay connection wrappers (`edges` →
  `node` = 2 levels per paginated hop) and the extension-namespace
  bridge (`species.entomology` = 1 level). A realistic
  list-of-species-with-specimens-and-localities query already lands at
  depth 10; 15 gives ~2–3 levels of headroom for common workflows
  while still flagging accidentally-recursive `parent { parent {
  parent ... } }` chains past the ~12 taxonomic ranks. Depth limits
  are *not* the cost defence — most depth-N traversals batch through
  loaders and do almost no extra work.
- **Max complexity: 1000** — the **cost defence**. Computed via
  async-graphql's `MaxComplexity` extension. Each scalar counts 1,
  each connection counts `requested_page_size`. A `first: 100`
  connection costs 100; three nested connections at default size cost
  8000 (over budget — rejected). This is the limit that actually
  protects the server from expensive queries; depth is supplementary.
- **Introspection in production**: **off**. Available only when
  `BMS_GRAPHQL_INTROSPECTION=on` (set in dev / staging).
- **Apollo `@defer` / `@stream`**: not supported in v1.

### 13. Media serving (extends DES-003)

- **Route**: `GET /v1/media/{imageId}/{size}`.
- **Sizes (enum)**: `THUMB` (250px on long side), `MEDIUM` (600px),
  `LARGE` (1000px), `ORIGINAL` (no resize). Matches the legacy
  thumb/middle/complete shape but renames for clarity.
- **Strategy**: presigned-URL redirect.
  1. Look up `:Image` by `imageId`. 404 if missing or `bytes = 0`
     (per Finding #08 in the data-quality report).
  2. Compute the size-suffixed key (`originals/<imageId>.jpg`,
     `renditions/<imageId>/thumb.jpg`, etc.).
  3. If `size != ORIGINAL` and the rendition does not exist, generate it
     on-demand and write it back to S3 (the first request pays the cost; later
     ones hit the cached object). On-demand keeps storage low until we know
     which sizes get used. Synchronous in v1; defer to a background queue if it
     becomes a latency problem.
  4. Issue a presigned `GET` URL with TTL **1 hour**.
  5. 302 redirect the client to the presigned URL.
- **CDN**: deferred. Header policy already CDN-friendly.
- **MIME**: stored on the `:Image` node (DES-002), passed through.

### 14. Authentication & Authorization

**Owned by [DES-007 — Authentication & Authorization](DES-007-authentication-authorization.md).**
DES-007 is the single coherent design for everything auth-related: the
`IdentityProvider` abstraction (with v1 concrete providers Local and
WorkOS), the `:User` node and composite `(providerId, subject)` join
key, the three-role model (`VIEWER` / `EDITOR` / `ADMIN`) and its
capability matrix, the user-management GraphQL surface, audit-by-stamp,
self-edit guards, and the build-path slices `EPIC002-F2-01..03`.

DES-007 supersedes DES-001 §6 ("API-layer authentication only, no
`:User` nodes") — the catalogue needs in-app authorization, so the
role model lives in the graph; identity provider integration stays
external.

The error codes DES-007 emits (`UNAUTHORIZED`, `FORBIDDEN`,
`USER_NOT_PROVISIONED`, `USER_DISABLED`, `SELF_DEMOTION_FORBIDDEN`,
`INVALID_CREDENTIALS`, `PASSWORD_TOO_WEAK`, `NOT_LOCAL_USER`,
`LOCKED_OUT`, `UNKNOWN_ISSUER`, `PROVIDER_UNAVAILABLE`) are part of
the §18 registry below.

### 15. Versioning

- **GraphQL**: no URL versioning. The schema evolves additively;
  field/type removal is preceded by `@deprecated` for at least one minor
  version. Breaking changes only at majors.
- **REST**: `/v1/` prefix on every REST route (only media in v1). Future REST
  endpoints inherit the prefix. Major bumps move to `/v2/`.
- **No content-negotiation versioning** (`Accept: application/vnd.bms.v1+json`).
  URL-prefix versioning is enough for a single-service API.

### 16. Request lifecycle (summary diagram)

```
HTTP request                                        OTel Collector
  ↓                                                ↑    ↑    ↑
TLS termination (Caddy/ALB — outside this svc)   traces metrics logs
  ↓                                                │    │    │
axum router                                        │    │    │
  ├─ otel context extraction (traceparent header) ─┘    │    │
  ├─ tower-trace (root span, OTel HTTP semconv) ────────┘    │
  ├─ auth middleware (verify JWT, populate request ext)      │
  ↓                                                          │
route dispatcher                                             │
  ├─ /graphql ─┐                                             │
  ├─ /v1/media/* ─┐                                          │
  └─ /{health,readyz,metrics} ←── Prometheus pull            │
                  ↓                (parallel to OTLP)        │
          handler (resolver or REST) ──── tracing events ────┤
                  ↓                       (bridged to OTel)  │
        repository layer (Cypher) / S3 client                │
                  ↓                                          │
           Neo4j / MinIO|S3 ────── db.* span attributes ─────┘
```

### 17. First vertical slice — Species browse (worked example)

This section makes the conventions tangible. The first slice exercises (in
order) every section above: GraphQL composition across crates, ID +
nullability, pagination, filter, sort, dataloader, error codes, transactions
(none — read-only), media presign, **and** the core/extension namespacing
pattern from §2.

The schema is split between two crates per DES-001 §3 and §2 above. Core
defines `Species`, `Image`, `Determination`; entomology defines `Specimen`,
`CollectionEvent`, `Locality`, `Note` plus the `SpeciesEntomologyExt` bridge
that hangs everything entomology-specific off `Species.entomology`.

#### Core-side schema (`bms-core`, `crates/core/src/api/species.rs`)

```graphql
extend type Query {
  node(id: ID!):       Node              # uniform fetch-by-global-id (§2)
  species(id: ID!):    Species
  speciesList(
    filter:  SpeciesFilter,
    orderBy: [SpeciesSort!],
    first:   Int = 20,
    after:   String
  ): SpeciesConnection!
  # (other top-level core queries: person, personList, organization,
  # organizationList, reference, referenceList, image, imageList, me, etc.)
}

# Common interface — every persisted entity implements it.
interface Node {
  id: ID!
}

# Agent — interface (not a union), so common fields are readable without
# fragmenting on type. `:Person` and `:Group` both implement it.
interface Agent {
  id:          ID!
  displayName: String!
}

type Species implements Node {
  # identity
  id:              ID!                # "species_<ulid>"
  taxonCode:       String!            # researcher-control code (curator-mutable)
  scientificName:  String!
  canonicalName:   String
  authorship:      String
  rank:            TaxonRank!
  status:          TaxonomicStatus!

  # core-to-core traversals
  parent:        Taxon
  acceptedName:  Species             # populated when this is a synonym
  synonyms:      [Taxon!]!
  images(first: Int = 5, after: String): ImageConnection!         # :Image is core
  determinations(first: Int = 20, after: String): DeterminationConnection!

  # audit (§14 audit-by-stamp)
  createdAt:  DateTime!
  createdBy:  User
  updatedAt:  DateTime!
  updatedBy:  User

  # extension namespaces (one per subdiscipline crate that extends this type)
  entomology: SpeciesEntomologyExt!
}

type Person implements Node & Agent {
  id:           ID!                   # "person_<ulid>"
  personCode:   String!               # researcher code (was legacy `shortName`)
  displayName:  String!               # Agent interface — full name for UI
  firstName:    String
  lastName:     String
  email:        String
  country:      String
}

type Group implements Node & Agent {
  id:           ID!                   # "group_<ulid>"
  groupCode:    String!               # researcher code (was legacy `shortName`)
  displayName:  String!               # Agent interface — group label for UI
  description:  String
}

type Organization implements Node {
  id:                ID!              # "organization_<ulid>"
  organizationCode:  String!          # institutional acronym (e.g. "IBUNAM")
  name:              String!
  country:           String
}

type Reference implements Node {
  id:             ID!                 # "reference_<ulid>"
  referenceCode:  String!             # citation key (e.g. "noguera-2007")
  title:          String!
  authorVerbatim: String
  year:           Int
  # ... other bibliographic fields ...
}

type Image implements Node {
  id:        ID!                      # "image_<ulid>"
  mime:      String
  bytes:     Int
  notes:     String
  url(size: ImageSize = MEDIUM): String!   # presigned URL per §13
}

type Determination implements Node {
  id:       ID!                       # "determination_<ulid>"
  date:     Date
  current:  Boolean!
  ofTaxon:  Taxon!
  by:       Agent                     # who determined (interface — Person | Group)
}

enum ImageSize { THUMB MEDIUM LARGE ORIGINAL }

enum TaxonRank {
  KINGDOM PHYLUM SUBPHYLUM CLASS SUBCLASS ORDER SUBORDER
  SUPERFAMILY FAMILY SUBFAMILY TRIBE GENUS SUBGENUS SPECIES
}

enum TaxonomicStatus { ACCEPTED SYNONYM }

# Reusable subtree (hop) filter. Defined once in bms-core; any filter that
# meaningfully scopes by taxon mounts it.
#
#   "All Cerambycidae specimens (any depth, synonyms included)"
#     → TaxonSubtreeFilter{ rootTaxonId: <fam>, maxDepth: null, includeSynonyms: true }
#
#   "Just direct species of this genus, no subspecies or forms"
#     → TaxonSubtreeFilter{ rootTaxonId: <genus>, maxDepth: 1, includeRoot: false }
#
#   "Exact taxon, no descent" (equivalent to taxonId: <x>)
#     → TaxonSubtreeFilter{ rootTaxonId: <x>, maxDepth: 0, includeRoot: true }
#
input TaxonSubtreeFilter {
  rootTaxonId:     ID!
  maxDepth:        Int           # nullable; null = unbounded walk down HAS_PARENT
  includeRoot:     Boolean = true
  includeSynonyms: Boolean = true
}

input SpeciesFilter {
  scientificName: StringFilter
  rank:           RankFilter
  status:         StatusFilter
  hasImages:      Boolean       # OK — :Image is core
  inSubtree:      TaxonSubtreeFilter   # taxa within a taxon's subtree
  AND: [SpeciesFilter!]
  OR:  [SpeciesFilter!]
  NOT: SpeciesFilter
}
```

**Cypher pattern** (`bms-core` repository, shared across consumers):

```cypher
// taxa in a subtree, synonyms-inclusive, bounded depth
MATCH (root:Taxon {taxonId: $rootTaxonId})
MATCH (t:Taxon)
WHERE
  // root itself, if includeRoot
  ($includeRoot AND t.taxonId = root.taxonId)
  // OR a descendant via HAS_PARENT walk, depth-bounded
  OR (t)-[:HAS_PARENT*1..$maxDepth]->(root)
  // OR a synonym pointing into either of the above, if includeSynonyms
  OR ($includeSynonyms AND EXISTS {
       MATCH (t)-[:SYNONYM_OF]->(accepted:Taxon)
       WHERE accepted.taxonId = root.taxonId
          OR (accepted)-[:HAS_PARENT*1..$maxDepth]->(root)
     })
RETURN t
```

The bounded variable-length match (`*1..$maxDepth`) is the key performance
property: it prevents a runaway traversal on the rare deep clade. When
`maxDepth` is null we substitute the unbounded `*1..` form.

Notice what is **not** here: no `Specimen`, no `CollectionEvent`, no
`Locality`. The core schema doesn't mention them — `bms-core` doesn't even
compile against `bms-entomology`. Filter operators on core fields only.

#### Entomology-side schema (`bms-entomology`, `crates/entomology/src/api/`)

Entomology adds *both*: (a) its own top-level entity queries on `Query` via
`MergedObject` (so callers can browse specimens / localities / collecting
events directly without going through species), and (b) the `entomology`
namespace fields on core types via `#[ComplexObject]` (so a species detail
page can drill into its specimens without a second round trip).

```graphql
# Top-level entomology queries — composed into Query via MergedObject (see §2)
extend type Query {
  specimen(id: ID!):       Specimen
  specimenList(
    filter:  SpecimenFilter,
    orderBy: [SpecimenSort!],
    first:   Int = 20,
    after:   String
  ): SpecimenConnection!

  collectionEvent(id: ID!): CollectionEvent
  collectionEventList(
    filter:  CollectionEventFilter,
    orderBy: [CollectionEventSort!],
    first:   Int = 20,
    after:   String
  ): CollectionEventConnection!

  locality(id: ID!): Locality
  localityList(
    filter:  LocalityFilter,
    orderBy: [LocalitySort!],
    first:   Int = 20,
    after:   String
  ): LocalityConnection!
}

# species_ext.rs — the typed-object bridge (#[ComplexObject])
extend type Species {
  entomology: SpeciesEntomologyExt!
}

type SpeciesEntomologyExt {
  specimens(first: Int = 20, after: String, filter: SpecimenFilter): SpecimenConnection!
  collectionEvents(first: Int = 20, after: String): CollectionEventConnection!
  localitiesCollected(first: Int = 20, after: String): LocalityConnection!
}

# Entomology entities (specimen.rs, collection_event.rs, locality.rs, note.rs)

type Specimen implements Node {
  id:                 ID!                    # "specimen_<ulid>"
  specimenCode:       String!                # researcher code (e.g. "BTCINS0010620")
  typeStatus:         String
  stageSex:           String
  abundance:          String
  preservationMedium: String

  # entomology-internal traversals
  collectionEvent: CollectionEvent!
  notes:           [Note!]!
  preparedBy:      [Person!]!     # :Person is core — OK to reference
  depositedAt:     Organization   # :Organization is core — OK to reference

  # back-edge to core
  determinations:  [Determination!]!   # :Determination is core
  ofTaxon:         Taxon!              # current determination's taxon (denormalised view)
}

type CollectionEvent implements Node {
  id:              ID!                  # "collectionevent_<ulid>"
  collectionCode:  String!              # researcher code for this collecting event
  dateCollected:   Date
  dateCollEnd:     Date
  method:          String

  locality:    Locality!
  collectors:  [Agent!]!     # core Agent interface (Person | Group); read displayName directly
  specimens(first: Int = 20, after: String): SpecimenConnection!
}

type Locality implements Node {
  id:             ID!                   # "locality_<ulid>"
  localityCode:   String!               # researcher code (e.g. "COLJILI3")
  country:        String                # raw legacy value (see Findings #07/#12/#15)
  stateProvince:  String
  district:       String
  name:           String                # corresponds to legacy `site`
  latitude:       Float
  longitude:      Float

  collectionEvents(first: Int = 20, after: String): CollectionEventConnection!
}

type Note implements Node {
  id:    ID!                            # "note_<ulid>"
  text:  String!
  date:  Date
  by:    Agent                          # interface — read displayName directly
}

input SpecimenFilter {
  # entomology-internal operators
  specimenCode:       StringFilter         # researcher-code lookup ("find specimen BTCINS0010620")
  typeStatus:         StringFilter         # e.g. eq: "Paratipo"
  stageSex:           StringFilter
  preservationMedium: StringFilter
  hasNotes:           Boolean
  collectedBetween:   DateRange

  # cross-cutting references to core entities (by id only — no type leakage)
  taxonId:            ID                   # specimens currently determined as this exact taxon
                                           #   (sugar for taxonInSubtree {rootTaxonId: X, maxDepth: 0})
  taxonInSubtree:     TaxonSubtreeFilter   # specimens whose current determination's taxon falls
                                           #   inside the named subtree (hop-bounded; see core schema)
  collectorId:        ID                   # :Person or :Group id
  depositedAtId:      ID                   # :Organization id

  # composition
  AND: [SpecimenFilter!]
  OR:  [SpecimenFilter!]
  NOT: SpecimenFilter
}

input CollectionEventFilter {
  collectionCode:           StringFilter         # researcher-code lookup
  dateCollectedBetween:     DateRange
  method:                   StringFilter
  localityId:               ID
  collectorId:              ID
  specimenTaxonInSubtree:   TaxonSubtreeFilter   # events that yielded any specimen in this taxon subtree
  AND: [CollectionEventFilter!]
  OR:  [CollectionEventFilter!]
  NOT: CollectionEventFilter
}

input LocalityFilter {
  localityCode:  StringFilter            # researcher-code lookup
  country:       StringFilter
  stateProvince: StringFilter
  district:      StringFilter
  name:          StringFilter
  hasCoordinates: Boolean
  AND: [LocalityFilter!]
  OR:  [LocalityFilter!]
  NOT: LocalityFilter
}

# Entomology also adds extension namespaces to other core types that
# need entomology-specific reverse traversals:

extend type Person {
  entomology: PersonEntomologyExt!
}
type PersonEntomologyExt {
  specimensCollected(first: Int = 20, after: String): SpecimenConnection!
  specimensPrepared(first: Int = 20, after: String): SpecimenConnection!
  specimensDetermined(first: Int = 20, after: String): SpecimenConnection!
}

extend type Organization {
  entomology: OrganizationEntomologyExt!
}
type OrganizationEntomologyExt {
  specimensDeposited(first: Int = 20, after: String): SpecimenConnection!
}
```

**File layout**:

```
crates/core/src/api/
  species.rs              Species type + Query.species / .speciesList resolvers
  image.rs                Image type + url(size) resolver
  determination.rs        Determination type
  taxon.rs                Taxon interface + lower-rank concrete types
  person.rs               Person + Group + Agent interface
  organization.rs         Organization
  reference.rs            Reference
  filters.rs              StringFilter, DateRange, etc. (generic input types)

crates/entomology/src/api/
  species_ext.rs          extend Species { entomology: SpeciesEntomologyExt! }
  person_ext.rs           extend Person { entomology: PersonEntomologyExt! }
  organization_ext.rs     extend Organization { entomology: OrganizationEntomologyExt! }
  specimen.rs             Specimen type + SpecimenFilter
  collection_event.rs     CollectionEvent type
  locality.rs             Locality type + LocalityFilter
  note.rs                 Note type
```

`bms-core` compiles standalone. `bms-entomology` imports `bms_core::api::{Species, Person, Organization, ...}` to extend them, but core stays unaware.

#### Example query — direct specimen browse (top-level)

For "give me all paratypes" or any admin browse view, callers go to the
top-level entomology query — no need to traverse through species:

```graphql
query AllParatypes($cursor: String) {
  specimenList(
    filter: { typeStatus: { eq: "Paratipo" } }
    orderBy: [{ field: CREATED_AT, direction: ASC }]
    first: 50
    after: $cursor
  ) {
    edges {
      node {
        catalogCode
        typeStatus
        ofTaxon { scientificName }
        collectionEvent {
          dateCollected
          locality { name, stateProvince }
        }
      }
    }
    pageInfo { hasNextPage, endCursor }
  }
}
```

For "all specimens of Cerambycidae" (unbounded subtree, synonyms included):

```graphql
query CerambycidaeSpecimens($familyId: ID!, $cursor: String) {
  specimenList(
    filter: { taxonInSubtree: { rootTaxonId: $familyId } }   # maxDepth defaults to null = unbounded
    first: 100
    after: $cursor
  ) {
    edges { node { catalogCode, ofTaxon { scientificName } } }
    pageInfo { hasNextPage, endCursor }
  }
}
```

For "direct species of this genus only — no subspecies, no forms" (bounded
hop, exclude the genus itself since we want species records):

```graphql
query GenusDirectSpecies($genusId: ID!) {
  specimenList(
    filter: {
      taxonInSubtree: {
        rootTaxonId: $genusId
        maxDepth: 1            # only species, not subspecies / varieties / forms
        includeRoot: false     # exclude the genus node itself (no specimen IS the genus)
      }
    }
    first: 200
  ) { edges { node { catalogCode, ofTaxon { scientificName, rank } } } }
}
```

For "exact taxon, ignoring any descendants" — the explicit form (equivalent to
the `taxonId: <x>` sugar):

```graphql
query ExactTaxonSpecimens($taxonId: ID!) {
  specimenList(
    filter: { taxonInSubtree: { rootTaxonId: $taxonId, maxDepth: 0, includeSynonyms: false } }
    first: 100
  ) { edges { node { catalogCode } } }
}
```

The `taxonInSubtree` operator is an explicit cross-cutting reference to a
core entity (`Taxon`) via its `ID!`. Entomology's `SpecimenFilter` never
names the `Taxon` *type* — just its id, threaded through the core-defined
`TaxonSubtreeFilter` input — so the core/extension separation holds even
when filters traverse the taxonomic spine.

#### Example query — Species-detail page (cross-crate, but seamless to the client)

```graphql
query SpeciesDetail($id: ID!) {
  species(id: $id) {
    scientificName
    rank
    images(first: 3) { edges { node { url(size: THUMB) } } }
    entomology {
      specimens(first: 10) {
        edges {
          node {
            catalogCode
            collectionEvent {
              dateCollected
              locality { name, stateProvince, country }
              collectors {
                __typename
                ... on Person { fullName }
                ... on Group  { name }
              }
            }
          }
        }
      }
    }
  }
}
```

The client crosses the architectural boundary at `entomology { ... }`. Future
botany support adds `botany { ... }` alongside without touching this query.

The slice ships **read-only** — no mutations yet. That keeps the first PR
focused on the resolver wiring + loader plumbing + axum middleware stack and
defers the transaction / idempotency design until a later slice. The
core and entomology fragments land in **two PRs** (F3-02 + F3-02b — see build
path below) so the boundary is enforced by the merge order, not just by
convention.

### 18. Error-code seed list

Initial registry (extended as features land). `HTTP` is the status returned
in the single-failure case per §6's waterfall; in the mixed-multi-root case
the response is 200 regardless. `Scope` is `field` (path-bearing, attach to
the affected field) or `operation` (no path; request short-circuits before
resolvers run).

| Code | HTTP | Scope | When |
|---|---|---|---|
| `NOT_FOUND` | 404 | field | Any entity-by-id lookup that doesn't resolve. `details: { entityType, id }` |
| `UNAUTHORIZED` | 401 | operation | Missing or invalid bearer token |
| `FORBIDDEN` | 403 | operation \| field | Role insufficient for the operation. `details: { have, required }` |
| `USER_NOT_PROVISIONED` | 403 | operation | Token valid, no `:User` row, auto-provisioning off (DES-006) |
| `USER_DISABLED` | 403 | operation | `:User.status = DISABLED` |
| `INVALID_CREDENTIALS` | 401 | operation | Local-login wrong username/password (DES-006) |
| `PASSWORD_TOO_WEAK` | 422 | field | Password fails policy. `details: { field, rule, minLength, got }` |
| `NOT_LOCAL_USER` | 400 | field | Password mutation called on a non-local user (DES-006) |
| `CODE_ALREADY_TAKEN` | 409 | field | Researcher code collides on a top entity. `details: { field, conflictingId, conflictingName }` |
| `SELF_DEMOTION_FORBIDDEN` | 409 | operation | Admin tried to demote / disable themselves |
| `CANNOT_DELETE_REFERENCED` | 409 | field | Delete attempted on a record with incoming references. `details: { incomingCount, sample: [...] }` |
| `CONCURRENT_MODIFICATION` | 409 | field | Optimistic-lock mismatch on update |
| `IDEMPOTENCY_CONFLICT` | 409 | operation | Mutation re-issued with same key but different payload |
| `PAGE_SIZE_EXCEEDED` | 400 | field | `first`/`last` over the max. `details: { max, requested }` |
| `CURSOR_FILTER_MISMATCH` | 400 | field | Cursor signed with a different filter than the current call |
| `EMPTY_COMPOSITION` | 400 | field | Empty `AND`/`OR` array in a filter input |
| `DEPTH_LIMIT_EXCEEDED` | 400 | operation | Query exceeds depth budget |
| `COMPLEXITY_LIMIT_EXCEEDED` | 400 | operation | Query exceeds complexity budget |
| `RATE_LIMITED` | 429 | operation | Generic throttle response. **Not emitted by the API in v1** (no rate-limiting middleware — see §10); may be returned by an upstream gateway. Code reserved so clients have a single shape to handle. |
| `LOCKED_OUT` | 429 | operation | Per-credential exponential lockout (DES-006). `Retry-After` set. Emitted by the API itself; not a rate-limit. |
| `UNKNOWN_ISSUER` | 401 | operation | JWT `iss` not registered with any provider (DES-006) |
| `PROVIDER_UNAVAILABLE` | 503 | operation | IdP JWKS unreachable (DES-006) |
| `DATABASE_UNAVAILABLE` | 503 | operation | Neo4j unreachable |
| `STORAGE_UNAVAILABLE` | 503 | operation | S3/MinIO unreachable |
| `INTERNAL` | 500 | operation \| field | Unhandled error. Body redacted to generic message + `requestId` per §6 |

## Open Questions (DM-Q-style)

Tracked here for review, not for v1 implementation.

### Open Question 1 — `catalogCode` / researcher-control codes

Carried over from the Phase B walkthrough. Researchers maintain their own
specimen and entry codes (separate from the ULID surrogates and the legacy
`_specimen` keys) for collection management. Three options surveyed:

- **(a)** Add a first-class `catalogCode: String` field to `:Specimen` and
  `:Taxon`. Index it. Surface it in the GraphQL schema.
- **(b)** Treat it as opaque legacy data — never first-class; surface only via
  `legacyExtra`.
- **(c)** Add a generic `:CatalogReference` node linked by `HAS_REFERENCE`
  with `scheme + code + assignedBy`. Multiple researcher-control schemes
  per specimen.

Recommendation: **(a)** for v1 (cheap, makes the field searchable), revisit (c)
if a second numbering scheme appears.

### Open Question 2 — Image rendition pipeline

§13 chose on-demand generation in v1. The on-demand-first-write step is
synchronous, which means a cold thumbnail request blocks the redirect. If
profiles show >500ms p95 on cold reads, move generation to a background worker
(probably `tokio` task pool with an in-memory dedup) before reaching for a
proper job queue.

### Open Question 3 — Subscription support

Not in v1. Trigger to add: a real-time admin-UI feature (live identification
updates, multi-curator collaboration). Mechanism if/when needed:
`async-graphql` WebSocket transport over the same axum router.

### Open Question 4 — Federation

Not planned. The catalogue is a single domain. Revisit only if a second
service legitimately co-owns part of the graph (e.g. a separate molecular-data
service that wants to extend `Specimen` with sequencing edges).

### Open Question 7 — Locale-aware sort collation

§5 keeps default Cypher sort semantics (codepoint-based) for v1. That
treats `Z < á` — fine for scientific names (ASCII-clean) but produces
weird-looking ordering in Spanish-language data such as `Person.lastName`
("Núñez" should sit between "Núñes" and "Nuñoz" naturally, but won't),
`Organization.name`, `Locality.country` (`México`, `República
Dominicana`), etc.

When this becomes user-visible enough to fix, the §5 framework absorbs
it with a single addition: an optional `locale: String` argument on
each list field (e.g. `personList(..., locale: "es-MX")`). The resolver
threads the locale into the Cypher `ORDER BY ... COLLATE` clause
(Neo4j 5.x supports ICU-keyed collation). Default could be a
deployment-level config (`BMS_DEFAULT_LOCALE`) so customers don't have
to send it on every query.

Picking a *minimum-viable* locale set first (probably `es-MX`, `en-US`,
`pt-BR`) avoids the rabbit hole of full ICU surface area on day one.

### Open Question 6 — Taxon-subtree filter semantics

**Resolved in v5.** `TaxonSubtreeFilter` (defined in `bms-core`) carries
four knobs: `rootTaxonId`, `maxDepth` (null = unbounded), `includeRoot`,
`includeSynonyms`. The Cypher implementation walks `HAS_PARENT` with a
bounded `*..maxDepth` quantifier and, when `includeSynonyms` is true,
unions in taxa reachable via one `SYNONYM_OF` hop. Default for
`includeSynonyms` is `true` because the public-facing catalogue use case
("show me all beetles in this family") expects synonym-inclusive results.

### Open Question 5 — OTel Collector deployment topology

DES-004 v2 commits the **application** to first-class OTel; it deliberately
does not commit the **Collector deployment shape**. Three viable options for
Phase D:

- **(a) Sidecar Collector per API instance.** Lowest latency for the app
  (UDS or `localhost:4317`), highest operational cost (one Collector per pod).
  Survives Collector restarts cleanly.
- **(b) Daemonset Collector** (one per node, in a Kubernetes setup) or a
  single host-level Collector process in Docker Compose. Good middle ground.
- **(c) Central Collector** as a separate service. Cheapest to operate, single
  point of failure, harder to back-pressure.

Recommendation when Phase D arrives: **(b)** for self-hosted; **(c)** if we
adopt a managed observability backend (Grafana Cloud, Honeycomb, Datadog OTel
ingest) where the "central Collector" is *their* hosted ingest endpoint.

This question doesn't block Phase C — the API ships OTLP-out either way; the
endpoint is just an env var.

## Build path (EPIC002 feature decomposition)

DES-004 is the umbrella API design under **EPIC002 — Backend API (Phase C)**.
The epic decomposes into four features; this document owns the slice list for
**F1** and **F3**. F2 and F4 belong to their own designs and carry their slice
lists there:

| Feature | Owner | Design |
|---|---|---|
| **F1 — API Scaffold** | this document | DES-004 §"F1 slices" below |
| **F2 — Authentication & Authorization** | [DES-007](DES-007-authentication-authorization.md) | F2 slice list in DES-007 §"Build path" |
| **F3 — API Implementation** | this document | DES-004 §"F3 slices" below |
| **F4 — Media** | [DES-008](DES-008-multi-modal-media.md) | F4 slice list in DES-008 §"Build path" |

Cross-feature ordering: F1 lands first (scaffold). F2-01 lands next so the
authorization stamp helpers exist before any mutation slice. F3 and F4
proceed in parallel once F1 + F2 are merged.

### F1 slices

| Card | Scope |
|---|---|
| `EPIC002-F1-01` | **Phase-C scaffold.** axum + async-graphql + neo4rs pool + middleware stack (JWT verification handoff to DES-007's registry, OTel SDK initialisation, tracing → OTel bridge, OTel logs appender, Prometheus parallel exporter, W3C traceparent extraction, request-id), `/health`, `/readyz`, `/metrics`, empty GraphQL root with `Query.capabilities` as the only public field. Smoke test: an outbound trace span lands in a local Collector container (`docker-compose` for dev). No domain schema yet. |

### F3 slices — API implementation

| Card | Scope |
|---|---|
| `EPIC002-F3-01` | **Species browse — core only.** `bms-core` schema fragment for `Species`, `Image`, `Determination`, plus `Query.species` / `speciesList`, repository, loaders. `cargo check -p bms-core` proves the crate compiles without `bms-entomology`. End-to-end test queries the live catalogue using the core schema only. |
| `EPIC002-F3-02` | **Species browse — entomology extension + top-level entomology browse.** Lands `SpeciesEntomologyExt` + the `#[ComplexObject]` bridge on `Species`, **plus** the `EntomologyQuery` fragment with `Query.specimen(id)`, `Query.specimenList`, `Query.collectionEventList`, `Query.localityList` composed into the root via `MergedObject`. Entity types: `Specimen`, `CollectionEvent`, `Locality`, `Note`, plus the filter inputs. Cross-crate dep direction enforced by `cargo deny`. End-to-end tests cover both query shapes from §17. |
| `EPIC002-F3-03` | `Person`, `Group`, `Organization` browse — `bms-core` only. |
| `EPIC002-F3-04` | Entomology extensions on `Person` and `Organization` (`PersonEntomologyExt`, `OrganizationEntomologyExt`) for reverse traversals (specimens collected / prepared / determined / deposited). |
| `EPIC002-F3-05` | References browse + nested `cites` edges — `bms-core` only. |
| `EPIC002-F3-06` | First mutation — curator-confirmed organisation merge (closes DM-Q4 from Phase B Finding #10). Establishes the transaction + idempotency-key pattern. |
| `EPIC002-F3-07` | Error-code registry doc + GraphQL extension that surfaces all known codes via introspection (dev only) and a generated reference page. |

Each slice follows the disposable-ETL-style lightness from the Phase B
process memory: commit + PR per slice, no heavy planning ceremony, but
each PR is independently mergeable + has its own validation evidence.

## Related Documents

- [DES-001 — Foundational Architecture](DES-001-foundational-architecture.md)
- [DES-002 — Graph Data Model](DES-002-graph-data-model.md)
- [DES-003 — Media File Management](DES-003-media-file-management.md)
- [Data-quality report](../validation/data-quality-report.html) — informs which
  fields the API must surface as nullable vs required (see §2 nullability).
