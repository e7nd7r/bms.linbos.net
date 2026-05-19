---
title: "DES-001: bms.linbos.net — Foundational Architecture & MySQL→Neo4j Migration"
date: 2026-05-17
status: approved
iteration: 11
author: Esteban Dorador
tags: [design, bms, architecture, neo4j, rust, graphql, migration, foundational, data-model, taxonomy, people]
priority: high
related_adrs: []
related_designs: [DES-002]
trackId: 6a0ba546c84d5f767e114bbd  # Trello [EPIC-001] https://trello.com/c/nJ41h1Pf
changelog:
  - 2026-05-17 (v1): Initial draft — Phase 1 (Problem Discovery)
  - 2026-05-17 (v2): Graph data model captured, split by concern (Taxonomy decided; Species,
    People, Collections, Specimens, Localities, References, Media, Projects scoped).
    Auth recorded as non-goal (API-layer only). Cross-cutting modeling principles added.
  - 2026-05-17 (v3): Media moves to S3-compatible object storage (decided); object-storage
    cross-cutting principle added; Media concern promoted to 🟡; watermark/rendition
    strategy + CDN added to Open Questions.
  - 2026-05-18 (v4): Adopted a modular monolith with a pragmatic ports-&-adapters scaffold
    (intent, not strict clean architecture). One crate per bounded context: generic `core`
    + `entomology` extension module, one-way dependency; each crate owns its own GraphQL/
    REST surface; `app` is a thin front door. ETL = disposable `app migrate` subcommand.
    Data model annotated with a Core/Entomology module map. Non-Goals amended. Architecture
    / Implementation / File Structure sections drafted. Darwin Core facade question dropped.
  - 2026-05-18 (v5): Architecture refined — dropped the literal `ports/` layer (trait
    abstractions are a domain concern); `adapters/` renamed `infra/` (`DatabaseAdapter`
    Neo4j + `CloudProvider` S3/MinIO); `repositories/` consume infra; wiring via axum DI
    (`State`/`Extension` + async-graphql `.data()`). Architecture/Implementation/File
    Structure sections updated to match.
  - 2026-05-18 (v6): Open Question 1 resolved — Admin UI = TypeScript + React on Next.js
    (separate monorepo app, GraphQL/REST client). Context table + File Structure +
    topology updated; removed from "still open".
  - 2026-05-18 (v7): Open Question 2 resolved — cutover = two-stage read-replica-first →
    final big-bang. "Migration entrypoint" expanded into "Migration & cutover strategy";
    Context table + Open Questions updated; cutover removed from "still open". Both
    Phase-6 questions now resolved.
  - 2026-05-18 (v8): People concern resolved (OQ 3/4/5) — distinct `:Person` / `:Group`
    (`HAS_MEMBER {memberNumber}`) / `:Organization`, with an `:Agent` umbrella over
    Person|Group only (data-justified by the legacy `_personnel._Group` overloading).
    People → ✅. OQ 10 broadened to person/group/org disambiguation + dedup.
  - 2026-05-18 (v9): Data model split out to **DES-002** (authoritative, living). The
    data-model sections here are **superseded** (kept for history). Build roadmap added
    (scaffold → migration+data-model → API → admin UI).
  - 2026-05-18 (v10): Data-model open questions relocated to DES-002 (DM-Q1–Q7). Media
    file-management & watermarking split into its own feature design **DES-003**. Open
    Questions section here reduced to the resolved architecture/people decisions + pointers.
  - 2026-05-18 (v11): Trello card set created (HANDOFF §7) — `[EPIC-001]` + 3 DESIGN docs
    cards + 5 feature cards `EPIC001-F1..F5` (Phases A–E). Epic id recorded as `trackId`
    in frontmatter.
  - 2026-05-18 (v12): **Status → approved.** Foundational architecture locked; build
    gate open (plan approved + Trello cards exist). DM-Q1/DM-Q5 deferred to be resolved
    on the fly during Phase B ETL, per DES-002's living-doc intent. Phase A scaffold
    (EPIC001-F1) authorized to start.
---

# DES-001: bms.linbos.net — Foundational Architecture & MySQL→Neo4j Migration

## Overview

`bms.linbos.net` is a greenfield **Biodiversity Management System**: a unified, graph-backed
platform for the LINBOS / Cerambícidos entomological species catalog. It replaces a legacy
three-repository stack whose shared relational core (`catalogo_linbos`, MySQL) models an
inherently graph-shaped domain — a taxonomic tree, a synonym graph, polymorphic
bibliographic links, and specimen/collection/locality chains — through denormalized columns
and bridge tables, with significant domain logic pushed into application code.

This design establishes the **foundational architecture**: the target Neo4j property-graph
data model (split by concern), the Rust service topology (axum + async-graphql with
targeted REST), and the strategy for migrating off MySQL without disrupting the live
catalog. It is the anchor document that subsequent designs (per-concern detail, API
contract, ETL, admin UI) build on.

## Goals

1. **Model the domain as a graph.** Represent taxonomy, synonymy, citations, specimens,
   localities, media, and people as first-class nodes and relationships in Neo4j CE,
   eliminating denormalized rank columns and polymorphic bridge tables.
2. **One Rust backend.** A single axum service exposing a primary GraphQL API
   (async-graphql) plus targeted REST endpoints for media/uploads/ops, replacing both the
   Django REST layer and the Yii admin's data layer.
3. **Safe migration.** Move the mature production dataset from MySQL to Neo4j with a
   repeatable, validated ETL, without a destructive big-bang risk to the live catalog.
4. **Cost-controlled infrastructure.** Self-hosted Neo4j Community Edition in the existing
   Docker/infra footprint — no managed-DB premium (Neo4j Aura, Neon-with-AGE not viable).
5. **Replatform off EOL stacks.** Retire Django 1.8, AngularJS 1.2, and Yii 1.1/PHP, all
   long past end-of-life, in favor of a maintained Rust + Neo4j stack.
6. **Preserve data fidelity & history.** No loss of records, synonym relationships,
   determination history, citations, or media attribution during migration.
7. **Unify the dual-site split via Projects.** Replace the legacy per-site database
   separation (LINBOS vs Cerambícidos México selected by `MYSQL_DBNAME` env + presentation
   config) with a **single graph** where `Project` is a first-class node, a species may
   belong to **one or more** projects, and site scope becomes a project-scoped API filter.
8. **Standards alignment.** Model taxonomy/nomenclature along Darwin Core / GBIF Backbone
   concepts (`taxonRank`, `parentNameUsageID`, `acceptedNameUsageID`) so the graph is
   coherent with established biodiversity informatics practice.

## Non-Goals

- **WordPress CMS migration.** `linbos-cms` (the two WordPress sites + their databases)
  is out of scope here; only the scientific catalog (`catalogo_linbos`) is migrated.
- **Rethinking the scientific data model.** We map the existing domain faithfully into a
  graph; we do not redesign taxonomic concepts, add new scientific features, or change the
  meaning of fields in this design.
- **Authorization / RBAC / user accounts.** No domain model for users, roles, or
  per-taxon permissions. API access is gated only at the transport layer (a configured
  static Bearer token, or a validated JWT — signature/issuer/expiry, claims **not** mapped
  to domain authz). Legacy `_Users`, `AuthItem`, `AuthItemChild`, `AuthAssignment` are
  **not migrated**. Conscious tradeoff: any token holder has full read **and write**;
  accepted because the data is research, non-critical, low blast radius. Tightenable later
  by splitting read/write tokens at the gateway with **zero data-model change**.
- **Public catalog UX redesign.** The new public-facing catalog UI is acknowledged but its
  detailed UX is a separate design; this document covers the data/API foundation it needs.
- **Generic biodiversity SaaS / multi-tenancy / configurable schemas.** The system is a
  **modular monolith**: a reusable generic *core* plus domain *extension modules*
  (entomology is the only one now), one-way dependency. It is **not** multi-tenant, **not**
  a configurable-schema platform, and does **not** rename the entomology domain to generic
  vocabulary — modules keep their own terminology. Other biodiversity domains would be
  *new modules*, not configuration.
- **Choosing a different graph database.** Settled: self-hosted Neo4j CE (see Context).

---

## Context & Decisions Already Made

Resolved during discovery/whiteboarding; inputs to this design, not open questions:

| Decision | Outcome | Rationale |
|---|---|---|
| Graph database | **Self-hosted Neo4j Community Edition** | Domain is graph-shaped; Neo4j/Cypher preferred; Aura (managed) too costly; Neon does **not** support Apache AGE (only `pg_graphql`, a different thing). CE is free, runs in existing Docker stack. |
| Repo scope | **Full system** (backend + API + new admin UI) | Greenfield monorepo replacing Django REST *and* Yii admin entirely. |
| Backend language | **Rust** | Team standard going forward; replaces PHP/Yii and Python/Django. |
| API style | **GraphQL-first (async-graphql) + targeted REST**, both on a single **axum** server | Graph domain maps naturally to GraphQL for catalog + admin CRUD; REST for file/image upload & serving, distribution-map bytes, health/webhooks. async-graphql is a route on axum, not a separate server. |
| Auth | **API-layer only** (static Bearer or validated JWT); no RBAC | Research data, non-critical; avoids the legacy Yii RBAC + family-ACL complexity entirely. |
| Taxonomy model | **Shape C — hybrid `:Taxon` + per-rank label + single `:HAS_PARENT` chain** | See Taxonomy concern below; Darwin Core/GBIF aligned. |
| Identity | **Surrogate ULID keys** (`*Id`) + legacy codes kept as indexed business keys | Kills the string-PK rename cascade that the legacy callbacks hand-maintain. |
| People model | **`:Person` is the only people concept**; `_Authors` folded in; roles are edges; no `:User` | See People concern below. |
| Media storage | **S3-compatible object storage** (private bucket, app-mediated access; MinIO for local dev) | Legacy stores media on the container filesystem; not portable/scalable. AWS S3 already in the infra footprint (backups). |
| Architecture | **Pragmatic layered modular monolith** — `domain·repositories·infra·actions·api` per crate (intent, not strict clean arch; no separate ports layer) | Clear domain separation; reusable core; each module owns its full slice incl. its GraphQL/REST surface; front door only wires via axum DI. |
| Module split | **`core` (generic) + `entomology` (extension)**, one crate per bounded context, one-way dep | Avoids per-layer crate fragmentation; entomology keeps its terminology; future domains = new modules, not config. |
| Migration tool | **Disposable `app migrate` subcommand** (not a separate crate/service) | One front door; ETL reuses module `actions`; explicitly throwaway post-cutover. |
| Admin UI | **TypeScript + React on Next.js** — separate monorepo app, GraphQL/REST client, built/deployed independently | Largest ecosystem for data-grid-heavy CRUD; mature GraphQL tooling; the single-language (Rust/Leptos) goal yielded to admin build speed. |
| Cutover | **Read-replica-first → final big-bang** (two-stage) | De-risks: catalog reads on the graph proven in production first; one-way sync only; legacy stays authoritative until a single final migration to a fresh prod instance. |

**Still open (tracked in Open Questions):**
- Nomenclature: verbatim vs structured authorship; `_Section`; `commonName` cardinality.
- ETL: `_Authors` ↔ `_personnel` dedup.

---

## Problem Analysis

### Current system (three repositories, one shared MySQL core)

```
                 ┌──────────────────────────┐
                 │  catalogo_linbos (MySQL)  │   26 tables, `_`-prefixed
                 │  taxonomy + specimens +   │   string PKs = taxon names
                 │  refs + media + people    │
                 └────────────┬──────────────┘
              ┌───────────────┼────────────────┐
              ▼               ▼                 ▼
   ┌────────────────┐ ┌────────────────┐ ┌──────────────────┐
   │ linbos-catalog │ │ catalog-admin  │ │   linbos-cms     │
   │   -frontend    │ │     -app       │ │  (WordPress ×2)  │
   │ Django 1.8 +   │ │ Yii 1.1 / PHP  │ │  + Docker/infra  │
   │ AngularJS 1.2  │ │ ActiveRecord   │ │  (out of scope)  │
   │ REST + Angular │ │ admin CRUD UI  │ │                  │
   └────────────────┘ └────────────────┘ └──────────────────┘
        public read         admin write        content sites
```

The scientific catalog is a single MySQL database read by a Django REST API (consumed by an
AngularJS public catalog) and written by a Yii 1.1 PHP admin CRUD app. The two never share
code or an API — they couple only through the database.

### Domain shape vs. relational implementation

The domain is a graph forced into relational tables:

- **Taxonomy is a tree, stored as an FK chain with denormalized intermediate ranks.**
  `Kingdom → Phylum → Class → Order → Family → Genus → Specie`, each PK being the taxon
  *name* string. Intermediate ranks that matter scientifically — Subfamily, Tribe,
  Suborder, Superfamily, Subgenus, Subspecies, Variety — are **not nodes**; they are plain
  columns on the row below them. Traversing or filtering the hierarchy means multi-table
  joins and string matching; the "real" rank structure is implicit.

- **Synonymy is a graph, emulated with a self-reference plus a bridge table.**
  Multiple `_specie` rows share a `ValidSpCode` pointing at the accepted name, with a
  `_synonymes` table alongside. There is **no foreign key** enforcing it, and application
  code (Yii `afterSave`) manually propagates `Distribution` across synonyms — domain
  invariants live in PHP, not the data layer.

- **Citations are polymorphic edges, emulated with a discriminator column.**
  `_referencelinks (TableNumber, RecordCode, ReferenceNo)` links a `_reference` to either a
  species (`TableNumber=2`) or a specimen (`TableNumber=1`). This is the classic
  polymorphic-association anti-pattern: no referential integrity, type dispatch in code.

- **Specimen provenance is a chain.** `Specimen → Collection → Locality`, plus `Personnel`
  referenced (by `ShortName` string) as collector / determiner, plus a `_dethistory`
  determination-history audit trail. Natural as a path in a graph; today it is four-table
  joins keyed on strings.

- **Media & attribution.** `_images` → `_specie` + `_Authors` (photographer). Distribution
  is a comma-separated string of Mexican state abbreviations on `_specie`.

- **Projects** are many-to-many with species via a `_project_sp` junction (`_projects` +
  `_project_sp`; the Yii `Specie` model exposes this as a `MANY_MANY` relation).

### Multi-site separation today (LINBOS vs Cerambícidos México)

The two public catalogs are **one Django codebase** pointed at a database via
`MYSQL_DBNAME` (`settings.py:65`); the `APPLICATION` flag only switches presentation —
title, logo, canonical URLs, image watermark (`settings.py:71–140`). The sites are thus
separated by **deployment + environment variable**, not by an in-application data filter.
Yet the schema *already* carries the right primitive — `Project` (`_projects`) with a
`Specie ↔ Project` many-to-many (`_project_sp`) — so "Cerambícidos" is conceptually a
**project subset** of the catalog, and a species can belong to one or more projects. The
migration should therefore collapse the per-site database split into a **single graph**
with `Project` as a first-class node and project-scoped API queries replacing separate
databases/deployments. (Note: `rest/models.py:413` `project` is an unrelated Personnel
affiliation string, not the species–project link.)

### Concrete pain points this design must remove

1. **Implicit hierarchy.** Scientifically meaningful ranks are columns, not entities;
   queries like "all taxa under subfamily X" are awkward and slow.
2. **Integrity in application code.** Synonym distribution propagation, reference re-linking
   on code change, and cascade-delete checks live in Yii callbacks — fragile, untested,
   and invisible to the other (Django) consumer.
3. **No referential integrity** on the graph-like links (synonyms, polymorphic citations).
4. **Two disconnected apps over one DB.** Read (Django) and write (Yii) share no contract;
   schema changes risk silent breakage; no single source of domain truth.
5. **End-of-life everything.** Django 1.8 (2015), AngularJS 1.2 (2014, EOL), Yii 1.1
   (legacy) — unmaintained, unpatched, hard to hire for, blocking modernization.
6. **String-keyed coupling.** Primary keys are human-readable names/codes; renaming a taxon
   means cascading string updates handled by hand in callbacks.
7. **Conflated "people".** `_personnel` (research staff), `_Authors` (photographers),
   `_Users` (logins), and nomenclatural authorship (free string) are four tangled,
   string-keyed notions of "person".

### Why a property graph + single Rust API resolves these

- Ranks, synonyms, citations, provenance become **explicit nodes/relationships** with
  Cypher traversals replacing recursive joins and code-side type dispatch.
- Domain invariants move into **one Rust service** with a typed schema and constraints,
  shared by both the public catalog and the new admin (one GraphQL contract).
- Neo4j CE keeps infra cost flat (self-hosted in the existing Docker footprint).
- A validated, repeatable **ETL** allows migrating the mature dataset without a risky
  big-bang (exact cutover strategy resolved in Phase 6).

---

> ⚠️ **SUPERSEDED — the data model now lives in
> [DES-002 — Graph Data Model](DES-002-graph-data-model.md)** (authoritative, living).
> The sections below (Cross-Cutting Modeling Principles through the per-concern Graph Data
> Model) are retained for decision history only and are **not** maintained here. Read
> DES-002 for the current model.

## Cross-Cutting Modeling Principles

These hold for **every** concern below:

1. **Surrogate identity.** Every node gets a stable `*Id` (ULID) as its key + unique
   constraint. Legacy codes/names (`SpeciesCode`, `ShortName`, taxon name strings) are kept
   as **indexed business-key properties** (`legacyKey`, `legacySource`) for ETL mapping and
   external references — never as the primary key. This removes the rename-cascade problem.
2. **Three-bucket rule for legacy columns.**
   - *Intrinsic scalar* (a name, a flag) → **property on the node**.
   - *Is itself an entity* (a citation, image, place, project, person) → **related node via
     an edge**, never a column.
   - *Count or rollup* (`NumberImages`, …) → **derived at read time**, never stored.
3. **Roles are relationships, not node types.** A person is a collector/determiner/
   photographer *by virtue of an edge*, not a label. Where a role carries its own data
   (e.g. a determination has a date), it becomes an **event node**, not a bare edge.
4. **Legacy extensibility carry-over.** `Custom1..3`, `jsondata`, `AuxiliaryFields` are
   **not** reproduced as designed schema. Real fields are promoted to typed properties; the
   genuinely freeform remainder is carried verbatim into a single `legacyExtra` blob
   property, flagged for post-migration rationalization.
5. **Provenance on every node.** `createdAt`, `updatedAt`, `updatedBy` (a **string** — JWT
   `sub` or configured actor label; no `:User` entity), plus `legacyKey`/`legacySource`.
6. **Binary media lives in object storage, not the graph and not local disk.** Nodes hold
   an immutable **S3 object key + content metadata** (mime, width, height, bytes,
   checksum) — never bytes, never a filesystem path. The bucket is private; the API
   mediates access (short-TTL presigned URLs or proxied/streamed). Local dev uses MinIO
   (S3-compatible) so there is no hard AWS dependency in development.

---

## Graph Data Model (by concern)

Maturity legend: **✅ Decided** · **🟡 Principle set, detail pending** · **⬜ Scoped only**.

### Module map

The data model is split across two code modules (crates); the dependency is **one-way**:
`entomology` → `core`, never the reverse. Neo4j is a single physical graph — this split is
a code / API / ownership boundary, not DB-enforced (see Architecture).

| Concern | Module |
|---|---|
| Taxonomy & nomenclature · People / Agents · References · Projects · Media · Geography & distribution | **core** |
| Collections / collecting events · Specimens · Determinations | **entomology** |

Borderline allocations (decided defaults, movable): Determination → *entomology*;
collecting-event → *entomology* now (promote to core only if a 2nd module needs it);
media `DEPICTS` — core owns `(:Image)->(:Taxon)`, entomology owns `(:Image)->(:Specimen)`.

### Concern: Taxonomy · Core ✅ Decided

**Legacy source:** `_kingdom, _phylum, _class, _order, _family, _genus, _specie` (FK spine
+ denormalized optional-rank columns).

#### Pattern analysis

**Shape A — label per rank** (`:Kingdom`, `:Family`, `:Genus`, … chained by `:HAS_PARENT`).

> **DISCARDED**: ~19 distinct labels; adding/reordering a rank is a schema change; optional
> ranks turn every traversal into ugly variable-length label unions.

**Shape B — single `:Taxon`, `rank` as a property**, one `(:Taxon)-[:HAS_PARENT]->(:Taxon)`.

> **Viable but not chosen**: arbitrary depth and a single traversal pattern (good), but
> rank-specific lookups lean entirely on a property index and read clunkier.

**Shape C — hybrid (CHOSEN)**: base label `:Taxon` **plus** a secondary per-rank label,
single `:HAS_PARENT` chain. A node is e.g. `(:Taxon:Species { rank:"species", … })`.

> **CHOSEN**: generic traversal via `:Taxon` *and* fast indexed rank lookups via `:Family`,
> etc. Matches Darwin Core/GBIF (`taxonRank` + `parentNameUsageID`). Cost: a write-time
> invariant that label ↔ `rank` agree, enforced in the single Rust write path.

**Shape D — materialized lineage property.**

> **DISCARDED as source of truth**: re-introduces the denormalization we are escaping.
> Permitted only as a *derived* read cache, never authoritative.

#### Chosen schema

- **Node:** `(:Taxon:<Rank> { … })` — every taxon carries `:Taxon` + exactly one rank
  label.
- **Rank encoding (full redundancy, accepted):** the rank is represented three ways —
  the secondary **label** (traversal anchor / fast scan), the **`rank` string** (clean
  scalar for the GraphQL layer, grouping, display), and the **`rankOrdinal` int**
  (ordering + the parent-above-child integrity rule, which a label provably cannot
  express). The "lean" alternative (drop `rank` string, derive from label/ordinal) was
  considered and rejected for now: the duplication is cheap and removes `labels()`
  list-order fragility and resolver complexity.
- **Relationship:** `(:Taxon)-[:HAS_PARENT]->(:Taxon)` — child→parent, mirrors Darwin
  Core `parentNameUsageID`. Exactly **one** parent for an accepted taxon (the
  classification spine). "All descendants of X" = the reverse traversal. Reclassification
  = rewire the single edge.
- **Optional ranks are nodes, present only when they exist.** Subgenus, subfamily, tribe,
  subspecies, variety, superkingdom, … are full `:Taxon` nodes slotted into the chain when
  present, simply absent when not. No query special-cases them (variable-length traversal).
  Consequence to internalize for resolvers: "the genus of X" is always *walk up to the
  first `:Genus`*, never "the direct parent".
- **Properties (intrinsic only):** `taxonId` (ULID), `rank`, `rankOrdinal`, `status`
  (`accepted` | `synonym`), `scientificName`, `canonicalName`, `nameAuthorship` (verbatim
  string, per node — see Species concern), `nomenclaturalCode`, `commonName`?, `published`?,
  provenance, `legacyKey`/`legacySource`, `legacyExtra`?.
- **Constraints/indexes:** unique `taxonId`; index on `canonicalName`, `legacyKey`, per
  rank-label; integrity rule `parent.rankOrdinal < child.rankOrdinal`; rank vocabulary is
  a controlled enum.
- **Synonym hook:** a synonym is a `:Taxon { status:"synonym" }` with **no children**,
  related via reserved `(:Taxon)-[:SYNONYM_OF]->(:Taxon)` (detailed in the Species concern).

#### Rank vocabulary (controlled, ordered) — derived from the legacy schema

| Ordinal | Rank | Spine? | Legacy source column |
|--:|---|:--:|---|
| 10 | superkingdom | | `_kingdom.Superkingdom` |
| 20 | kingdom | ● | `_kingdom.Kingdom` (PK) |
| 30 | subkingdom | | `_phylum.Subkingdom` |
| 40 | phylum | ● | `_phylum.Phylum` (PK) |
| 50 | subphylum | | `_class.Subphylum` |
| 60 | class | ● | `_class._Class` (PK) |
| 70 | subclass | | `_order.SubClass` |
| 80 | superorder | | `_order.Superorder` |
| 90 | order | ● | `_order._Order` (PK) |
| 100 | suborder | | `_family.Suborder` |
| 110 | superfamily | | `_family.Superfamily` |
| 120 | family | ● | `_family.Family` (PK) |
| 130 | subfamily | | `_genus.Subfamily` |
| 140 | tribe | | `_genus.Tribe` |
| 150 | genus | ● | `_genus.Genus` (PK) |
| 160 | subgenus | | `_specie.Subgenus` |
| 170 | species | ● | `_specie.SpeciesCode` / `SpeciesName` |
| 180 | subspecies | | `_specie.Subspecies` |
| 190 | variety | | `_specie.Variety` |

(Ordinals gapped by 10 to allow future insertion. `_specie._Section` is **unresolved** —
see Open Questions; not yet placed in the vocabulary.)

### Concern: Species & Nomenclature 🟡 Principle set

**Legacy source:** `_specie` (the catalog's center of gravity), `_synonymes`,
`_specie.ValidSpCode`.

- Species/subspecies/variety **are `:Taxon` nodes** (ranks 170/180/190); they are not a
  separate node type. This concern covers the *species-centric* data and the
  accepted/synonym dimension layered on the taxonomy spine.
- **Authorship is distributed to the node it describes.** One legacy `_specie` row's
  `SpeciesAuthor` / `SubspAuthor` / `VarietyAuthor` land on the `:Species` / `:Subspecies`
  / `:Variety` nodes respectively. `nameAuthorship` is kept **verbatim** (citation
  fidelity, incl. zoological parentheses); structured author + optional
  `(:Taxon)-[:NAME_AUTHORED_BY]->(:Person)` is deferred (model leaves room — Open Q).
- **Accepted vs synonym:** `status` property + `(:Taxon {status:"synonym"})
  -[:SYNONYM_OF]->(:Taxon {status:"accepted"})`. Synonyms carry no `:HAS_PARENT` children.
  The legacy `ValidSpCode` self-reference and `_synonymes` table both collapse into
  `:SYNONYM_OF`. Detailed synonym pass (incl. distribution propagation that legacy did in
  PHP) pending.
- **Species properties:** `commonName` (single string today — cardinality Open Q),
  `published` flag, `_Section` (unresolved). `NumberImages` is **dropped** (derived).
- Distribution, images, references, projects attached to a species are **edges**, owned by
  their own concerns below — never species columns.

### Concern: People / Agents · Core ✅ Decided

**Legacy source:** `_personnel` (PK `ShortName`, with a `_Group` flag that overloads the
table to represent *both* individuals and teams), `_Authors` (photographers),
`_group_personnel` (group→member links with `MemberNumber`); `_Users`/`AuthItem*`
**not migrated**.

- **Three distinct node types** — the legacy `_personnel` overloading is untangled:
  - **`:Person`** — an individual. Pure scientific provenance; exists with or without a
    login (most never do; many are historical/dead).
  - **`:Group`** — a named team/expedition with explicit, ordered membership:
    `(:Group)-[:HAS_MEMBER {memberNumber}]->(:Person)` (faithful from `_group_personnel`).
  - **`:Organization`** — an institution, from the `Institution` (affiliation) and
    `TypeDepository` free strings, deduplicated into shared nodes.
- **`:Agent` umbrella label on `:Person` and `:Group` only** (**not** `:Organization`).
  Justified by the data, not speculation: legacy attribution (`_collection.CollectedBy`,
  `_specimen.DeterminedBy`, `PreparedBy`) is an FK to `_personnel`, which may be an
  individual *or* a team. GraphQL: an `Agent` interface implemented by `Person` and
  `Group`.
- **Role edges:**
  - `(:CollectionEvent)-[:COLLECTED_BY]->(:Agent)`,
    `(:Determination)-[:DETERMINED_BY]->(:Agent)`,
    `(:Specimen)-[:PREPARED_BY]->(:Agent)` — target Person **or** Group.
  - `(:Image)-[:PHOTOGRAPHED_BY]->(:Person)` — individuals only (`_Authors`).
  - `(:Person)-[:AFFILIATED_WITH]->(:Organization)`;
    `(:Specimen)-[:DEPOSITED_AT]->(:Organization)` — type depository (an *entomology→core*
    edge; `:Organization` lives in core).
- **No `:User`, no RBAC** — decoupling by *deletion*, not indirection (see Non-Goals /
  Auth). `updatedBy` is a string property, not a relationship.
- **`_Authors` folded into `:Person`** — a photographer is a `:Person` playing a role on
  an image; one human who collected *and* photographed *and* had a login is **one
  `:Person`**.
- **Properties:** `:Person {personId (ULID), fullName, name parts, contact,
  legacyShortName, provenance}` · `:Group {groupId, name, legacyShortName}` ·
  `:Organization {orgId, name, country, legacyName}`.
- **ETL:** split `_personnel` into `:Person` vs `:Group` by the `_Group` flag, build
  `HAS_MEMBER` from `_group_personnel`, resolve each
  `CollectedBy`/`DeterminedBy`/`PreparedBy` string to the correct `:Agent`, and dedup
  `Institution`/`TypeDepository` into `:Organization` (Open Question 10).

### Concern: Collections (collecting events) ⬜ Scoped

**Legacy source:** `_collection` (`CollectionCode`, `LocalityCode`, `CollectedBy`, dates,
`Site`, `_Method`, `_Source`, X/Y coords, accuracy).

- `:CollectionEvent { collectionId, dateCollected, dateCollEnd, site, method, source,
  xCoordinate, yCoordinate, xyAccuracy, legacyKey }`.
- Edges: `-[:AT_LOCALITY]->(:Locality)`, `-[:COLLECTED_BY]->(:Person)` (or Agent),
  `<-[:FROM_COLLECTION]-(:Specimen)`. Detail pending.

### Concern: Specimens ⬜ Scoped

**Legacy source:** `_specimen`, `_dethistory`, `_specimennotes`.

- `:Specimen { specimenId, abundance, medium, storage, typeStatus, stageSex, dates,
  legacyKey }`.
- Edges: `-[:FROM_COLLECTION]->(:CollectionEvent)`, `-[:PREPARED_BY]->(:Person)`,
  `-[:HAS_DETERMINATION]->(:Determination)`, `-[:HAS_NOTE]->(:Note)`.
- **`:Determination` is an event node** (not a bare edge): `{ date, sequence }`
  `-[:DETERMINED_BY]->(:Person)` and `-[:OF_TAXON]->(:Taxon)`. This replaces both
  `_specimen.DeterminedBy/DateDetermined` and the `_dethistory` audit trail with one
  uniform determination-history list. Detail pending.

### Concern: Localities & Distribution ⬜ Scoped

**Legacy source:** `_locallity`; `_specie.Distribution` (CSV of Mexican state abbrevs).

- `:Locality { localityId, name, country, stateProvince, district, latitude, longitude,
  latLongAccuracy, elevation, legacyKey }` ← `_collection -[:AT_LOCALITY]->`.
- **Distribution becomes edges, not a CSV string:** `(:Taxon)-[:OCCURS_IN]->(:Region)`,
  with a controlled `:Region` set (Mexican states; candidate scheme ISO 3166-2:MX —
  Open Q). The legacy PHP synonym-distribution propagation is replaced by querying through
  `:SYNONYM_OF` at read time (no stored duplication). Detail pending.

### Concern: References / Bibliography ⬜ Scoped

**Legacy source:** `_reference`, polymorphic `_referencelinks (TableNumber, RecordCode,
ReferenceNo)`.

- `:Reference { referenceId, referenceType, author, editor, title, journalOrEditedBook,
  volume, pages, year, placePublished, publisher, url, legacyKey }`.
- The polymorphic discriminator is **dissolved into typed edges**:
  `(:Taxon)-[:CITED_IN]->(:Reference)` (legacy `TableNumber=2`) and
  `(:Specimen)-[:CITED_IN]->(:Reference)` (legacy `TableNumber=1`). No `TableNumber`, no
  code-side type dispatch, real integrity. Detail pending.

### Concern: Media / Images 🟡 Principle set

**Legacy source:** `_images` (`_file`, `notes`, `SpeciesCode`, `author_id`→`_Authors`).
Legacy stores files on the container filesystem (`BMS_IMAGES_PATH=/usr/src/app/media/
images/`) and **watermarks on-the-fly** with PIL at request time (logo + URL +
photographer) at three sizes; the watermark **logo is per-project** (`linbos_logo` vs
`ceramex_logo`, `settings.py:139`); delete = filesystem `unlink()`.

- **Decided — S3-compatible object storage** (see cross-cutting principle 6). The `:Image`
  node carries an **object key + content metadata**, not a path:
  `:Image { imageId, objectKey, mime, width, height, bytes, checksum, notes, legacyKey }`.
- Edges: `(:Image)-[:DEPICTS]->(:Taxon)`, `(:Image)-[:PHOTOGRAPHED_BY]->(:Person)`.
- **Binary bytes served via REST** (not GraphQL): upload = multipart → S3; read =
  presigned URL or proxied/streamed by the axum media routes. `_specie.NumberImages`
  dropped (derived count via `count{ (t)<-[:DEPICTS]-(:Image) }`).
- **Open — watermark/rendition strategy** (genuine fork, driven by the per-project logo):
  - *A. Pre-generate at upload* — all watermarked sizes baked to S3; cheap CDN reads, but
    multi-project images need multiple baked variants and a logo change reprocesses the
    bucket.
  - *B. On-the-fly on read* — store original only; resize+watermark per request; faithful
    to legacy, per-project-correct, compute per request (CDN-mitigated).
  - *C. Hybrid (leaning)* — store original + **unwatermarked** size renditions; apply the
    per-project watermark on read with CDN/edge caching keyed on `imageId+size+project`;
    logo change = cache invalidation only, no bucket reprocessing.
- **Migration step:** ETL bulk-uploads the existing `media/images/` files to S3 keyed by
  `imageId`, checksum-verifies, and maps legacy `_images._file` → `objectKey`.

### Concern: Projects & Multi-site scoping ✅ Decided (concept)

**Legacy source:** `_projects`, `_project_sp` (Specie ↔ Project M2M).

- `:Project { projectId, name, legacyKey }`;
  `(:Taxon)-[:IN_PROJECT]->(:Project)` (a species/taxon belongs to **one or more**).
- **LINBOS** and **Cerambícidos México** become `:Project` nodes. The legacy per-database
  / per-deployment split is replaced by a **project-scoped filter at the API layer**
  (single graph). Presentation (title/logo/URL/watermark) becomes per-project API config,
  not separate databases.

### Concern: Authentication ✅ Decided (as Non-Goal)

API-layer only: configured static **Bearer** token or **validated JWT** (signature,
issuer, expiry; claims not mapped to authz). No `:User`/`:Role`/ACL nodes. `_Users`,
`AuthItem`, `AuthItemChild`, `AuthAssignment` not migrated. See Non-Goals for the
accepted tradeoff and the later read/write-token tightening path.

---

## Chosen Approach (system topology)

**Style: pragmatic layered modular monolith.** Layers (`domain → repositories → infra`,
with `actions` orchestrating and `api` on top) are kept clear by *intent*, not folder
dogma — explicitly **not** strict clean architecture. **Trait abstractions are a domain
concern** (no separate "ports" layer); no ceremony where it does not pay (domain may
touch infra if abstracting it earns nothing).

### Modules

- **One crate per bounded context** — `core` (generic biodiversity) and `entomology`
  (extension module). `entomology` depends on `core`; **`core` never depends on a module**,
  enforced at compile time by the crate graph.
- Each crate **fully owns its slice**: `domain` (entities, rules, **and the repository
  trait abstractions it needs**), `repositories` (data access), `infra`
  (`DatabaseAdapter` = Neo4j; `CloudProvider` = S3/MinIO), `actions` (use-cases), **and
  its own GraphQL types/resolvers + REST handlers**. Repositories may consume
  `DatabaseAdapter` and/or `CloudProvider`. A module ships its API surface; it is not
  assembled elsewhere.
- **`app` is the front door and nothing else.** It builds `infra` + `repositories`,
  registers them via **axum DI** (`State`/`Extension`, plus `async-graphql` schema
  `.data()` for resolver context), **merges** the core + module GraphQL schemas
  (`async-graphql` merged Query/Mutation roots) and REST routers, mounts a single axum
  server, and runs. No business logic lives here.

### Runtime shape (single axum server)

```
            ┌──────────────────────── app (front door) ────────────────────────┐
 client ─▶  │ axum router                                                       │
            │  ├─ POST/GET /graphql → merged async-graphql (core ⊕ entomology)  │
            │  ├─ /media/*  (REST)  → image upload / presigned / streamed bytes │
            │  └─ /health           → liveness / readiness                      │
            │ wiring: build infra + repositories → axum State/Extension (DI)   │
            └───────────────┬──────────────────────────────┬───────────────────┘
                            ▼                              ▼
                       core crate                  entomology crate (→ core)
          domain·repositories·infra·actions·   domain·repositories·infra·actions·
          api(graphql+rest)                    api(graphql+rest)
                            │                              │
                            ▼                              ▼
                  Neo4j CE (one graph, Docker)       S3 / MinIO (media)
```

### Resolved design tensions

1. **Repository methods are use-case/query-oriented, not a generic `Repository<T>`.** A
   graph DB's value is traversal; a generic repository would either leak Cypher or kill it.
   Repository traits (declared in `domain`) read like intentions (`lineage(taxonId)`,
   `descendants(taxonId, rank)`, `resolveSynonym`), implemented by Cypher in
   `repositories/` over the `DatabaseAdapter`. Domain stays pure only where real invariants
   live (rank order, single accepted parent, accepted/synonym status); thin CRUD is not
   over-abstracted.
2. **Cross-module reads keep the one-way dependency.** "Specimens of a taxon" must not pull
   `entomology` into `core`. Modules never mutate core types; the `entomology` crate
   contributes its **own** query roots (e.g. `specimensForTaxon(taxonId)`) that `app`
   merges. The boundary holds in the GraphQL surface too.
3. **Honest caveat.** Neo4j is **one physical graph**; module isolation is *compile-time +
   schema-ownership*, **not** DB-enforced. The discipline lives in the crate graph and
   review, not the database.

### Migration & cutover strategy

ETL is a **throwaway `app migrate` subcommand** (alongside `app serve`), reusing module
`actions` plus a MySQL-source reader in `infra`. Explicitly temporary scaffolding — removed
once cutover completes; it does **not** become a permanent feature or service.

**Two-stage cutover (read-replica-first → final big-bang):**

1. **Read-replica / staging.** MySQL + Yii admin remain the **system of record**.
   `app migrate` runs **idempotently/repeatedly** as a one-way MySQL→Neo4j projection
   (+ media→S3) into a **staging** Neo4j. The public catalog is repointed to the new Rust
   API against staging to validate the model and performance under production-like load.
   The new Next.js admin and write paths are exercised here too, but **staged writes are
   non-authoritative** — re-projection overwrites them; real curation continues in the
   legacy Yii/MySQL until cutover. Read-phase rollback = point the catalog back at Django.
2. **Final cutover (big-bang).** Once everything is verified, freeze legacy writes, run a
   single authoritative `app migrate` into a **fresh production** Neo4j instance, validate
   (record counts, referential integrity, lineage/synonym correctness, media checksums),
   flip the public catalog + new admin to prod, and **decommission** MySQL/Yii/Django
   (retained as cold backup initially).

`app migrate` must therefore be **idempotent and re-runnable** (upsert by `legacyKey`)
and paired with a **validation harness** — the property that makes the staging projection
possible *and* the final big-bang safe to rehearse.

### Infra

Neo4j CE runs in the existing Docker footprint (one graph). The Neo4j driver pool
(`neo4rs`) is the `DatabaseAdapter`; S3/MinIO is the `CloudProvider` (MinIO for local dev).
No managed-DB premium (consistent with the cost goal).

### Admin UI (separate app)

The admin UI is **TypeScript + React on Next.js**, a standalone app in the monorepo
(`admin/`, **not** a Rust crate). It is a pure client of the same front door — GraphQL for
domain CRUD, REST for media upload/serving — with its own build and deploy lifecycle,
independent of the Rust service. It holds no domain logic; the API is the single contract
shared with the public catalog. (Polyglot monorepo: Rust workspace + this TS app.)

## Implementation Structure

- **Per-crate internal layout** (intent folders, freely pragmatic — *not* crate-enforced
  layers): `domain/` (entities, rules, repo trait abstractions) · `repositories/` (data
  access) · `infra/` (`DatabaseAdapter`, `CloudProvider`) · `actions/` (use-cases) ·
  `api/{graphql,rest}/` · `lib.rs`. Repositories may consume `DatabaseAdapter` and/or
  `CloudProvider`.
- **Schema/route composition contract.** Each module crate exposes a small public surface
  the front door consumes — conceptually: `graphql() -> (QueryFragment, MutationFragment)`
  and `rest_router() -> axum::Router` — wired through `async-graphql` merged objects.
  `core` exposes the `Taxon` GraphQL type (Shape C: a `Taxon` with rank-tagged fields);
  `entomology` exposes `Specimen`/`CollectingEvent` plus cross-cutting query roots like
  `specimensForTaxon` without touching `core` types.
- **Front door (`app/main.rs`).** Parse config → build `infra` (Neo4j pool, S3/MinIO
  client) → build `repositories` → register in axum `State`/`Extension` and the
  `async-graphql` schema `.data()` → merge GraphQL + REST → serve. Subcommands: `serve`
  (the service) and `migrate` (disposable ETL).
- **Constraints/indexes** are owned by `core`/module repositories and applied idempotently
  at startup/migration (unique `*Id`, per-rank-label indexes, `parent.rankOrdinal <
  child.rankOrdinal` rule). Detailed Cypher DDL: Phase 5.

## File Structure

```
bms.linbos.net/
├─ Cargo.toml                       # workspace
├─ crates/
│  ├─ core/                         # generic biodiversity — one crate, all of it
│  │  └─ src/
│  │     ├─ domain/                 # entities, rules + repo trait abstractions
│  │     │                          #   (taxon, person, reference, project, media, geo)
│  │     ├─ repositories/           # data-access layer (consume infra)
│  │     ├─ infra/                  # DatabaseAdapter (Neo4j) · CloudProvider (S3/MinIO)
│  │     ├─ actions/                # use-cases (glue)
│  │     ├─ api/{graphql,rest}/     # core's own schema + handlers
│  │     └─ lib.rs
│  ├─ entomology/                   # extension module — depends on `core`
│  │  └─ src/                       # domain·repositories·infra·actions·api(gql+rest)
│  └─ app/                          # front door (bin) — thin, no business logic
│     └─ src/main.rs                # serve | migrate (disposable ETL); axum DI wiring
├─ admin/                           # admin UI — TypeScript + React on Next.js
│                                   #   (separate app; GraphQL + REST/media client;
│                                   #    own build/deploy; no domain logic)
├─ docs/{designs,adr}/
└─ docker-compose.yml               # Neo4j CE + MinIO (local)
```

## Implementation Plan

**Build roadmap (sequential; data-model design iterates *throughout*, in DES-002):**

1. **Phase A — Scaffold.** Cargo workspace + `crates/{core,entomology,app}` with the
   intent folders (`domain/repositories/infra/actions/api`); `app` bin with clap
   `serve | migrate` subcommands (stubs); `docker-compose.yml` (Neo4j CE + MinIO);
   compiles green. *No domain logic yet.*
2. **Phase B — Migration + data model.** Build the disposable `app migrate` ETL
   (MySQL→Neo4j + media→S3) **concern by concern**, iterating DES-002 as legacy reality
   surfaces. Each concern is "done" only when loaded **and** the validation harness passes
   (counts, referential integrity, lineage/synonym correctness, media checksums). Runs
   idempotently into the **staging** graph (read-replica stage of the cutover).
3. **Phase C — API.** Only **after the model migration is fully validated**: implement the
   GraphQL (async-graphql) + REST surface per crate, merged at the `app` front door.
4. **Phase D — Admin UI.** Next.js admin against the API.
5. **Phase E — Final cutover.** Single authoritative `migrate` into fresh prod Neo4j;
   flip catalog + admin; decommission MySQL/Yii/Django (see *Migration & cutover
   strategy*).

The API (C) is intentionally gated behind a fully validated model migration (B) — the ETL
+ validation harness is the forcing function that proves the DES-002 model against real
data before any API is built on it.

## Open Questions

1. **Admin UI stack** — **DECIDED:** TypeScript + React on **Next.js**. A separate app in
   the monorepo (not a Rust crate); a GraphQL client (+ REST for media), built and deployed
   independently of the Rust service. _Discarded: Rust/WASM Leptos, Rust + HTMX._
2. **Cutover strategy** — **DECIDED:** two-stage **read-replica-first → final big-bang**.
   Stage 1: idempotent one-way MySQL→Neo4j projection into a *staging* graph; public
   catalog repointed there to validate; staged writes non-authoritative (legacy stays
   system of record). Stage 2: single authoritative migration into a fresh prod Neo4j +
   legacy decommission. See *Migration & cutover strategy*. _Discarded: strangler/dual-run
   (bidirectional sync fights the deliberate remodel); pure big-bang (no de-risking)._
3. **People — `:Organization`** — **DECIDED:** distinct `:Organization` node (from
   `Institution`/`TypeDepository`), separate from `:Person`; `AFFILIATED_WITH` /
   `DEPOSITED_AT` edges. _Discarded: institution as Person properties._
4. **People — `:Group` / umbrella** — **DECIDED:** first-class `:Group` with explicit
   `HAS_MEMBER {memberNumber}`; an `:Agent` umbrella over **Person | Group only**
   (Organization excluded) for attribution edges. Justified by the legacy
   `_personnel._Group` overloading — the polymorphism is real data. _Discarded:
   Person-only/groups-deferred; full `Person|Organization|Group` umbrella._
5. **People — node naming** — **DECIDED:** concrete `:Person` / `:Group` /
   `:Organization`, with `:Agent` as the shared umbrella label (Darwin Core / Goal 8
   aligned). _Discarded: `:Person`-only naming with no umbrella._
Items 1–5 above are **resolved decisions**, retained here as architecture/people
decision history.

**Data-model open questions** (authorship, `_Section`, `commonName`, distribution region
scheme, person/group/org dedup, authorship↔references coherence) now live in
**[DES-002 — Graph Data Model](DES-002-graph-data-model.md)** as DM-Q1–Q7.

**Media file-management & watermarking** is now its own feature design:
**[DES-003 — Media & File Management](DES-003-media-file-management.md)**.

## References

- Darwin Core — Taxon class (`taxonRank`, `parentNameUsageID`, `acceptedNameUsageID`,
  `scientificName`, `scientificNameAuthorship`, `nomenclaturalCode`).
- GBIF Backbone Taxonomy — rank vocabulary & accepted/synonym name-usage model.
- Neo4j data modeling guidance — "labels are access paths, not data"; multi-label nodes.
- (Phase 2 research compilation pending: `neo4rs`, async-graphql, MySQL→Neo4j ETL tooling.)

## Related Documents

- Legacy source repos: `linbos-catalog-frontend`, `catalog-admin-app`, `linbos-cms`
- Trello: board `bms.linbos.net` (`68eea85fdae5f0255085e1da`); tracking epic TBD (`trackId`).
