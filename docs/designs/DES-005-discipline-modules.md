---
title: "DES-005: Discipline Modules — Enablement, Composition & Capabilities"
date: 2026-05-21
status: draft
iteration: 1
author: Esteban Dorador
tags: [design, bms, architecture, modules, feature-flags, capabilities, ui-contract, multi-discipline]
priority: high
related_adrs: []
related_designs: [DES-001, DES-002, DES-004]
changelog:
  - 2026-05-21 (v1): Initial draft. Establishes the discipline-module lifecycle
    and the contract between backend and UI for module-aware rendering.
    Two-layer toggling (compile-time cargo features + runtime env config),
    module registry pattern, `Query.capabilities` endpoint, single UI build
    that adapts per deployment via capabilities, ETL + CLI surface scoped per
    module, build/CI matrix for the core-only minimal binary. DES-001 §3
    (modular monolith) and DES-004 §2 (cross-crate schema composition) are
    extended — DES-005 is the system-level "how do these compose at run time"
    answer they referenced but didn't specify.
---

# DES-005: Discipline Modules — Enablement, Composition & Capabilities

## Overview

DES-001 chose a modular monolith with one crate per bounded context
(`bms-core` + `bms-entomology` today; `bms-botany`, `bms-mycology`, etc.
plausibly tomorrow). DES-004 specified *how* those crates compose into a
single GraphQL schema (typed-object extensions via `#[ComplexObject]` and
root-Query merging via `MergedObject`). What DES-001 and DES-004 deferred is
the operational question:

> **How do we turn a discipline module on and off, and how does that propagate
> from the binary through to the admin UI without forking either?**

This document is the answer. It specifies the lifecycle of a discipline
module (compiled in → enabled → with data), the two layers at which it can
be toggled, the module-registry pattern that lets a crate contribute its
schema / routes / CLI / ETL in one place, the `Query.capabilities` endpoint
that lets the UI discover which modules are live, and the admin-UI
contract that consumes it.

## Scope

- Backend: how a discipline module registers itself; how the binary is built
  with a subset of modules; how the schema and HTTP routes are composed at
  startup; how the CLI surface (`app migrate ...`) is scoped per module.
- Wire contract: a single GraphQL query the UI uses to discover what's
  available (`Query.capabilities`), and the conventions for how disciplines
  describe themselves.
- Admin UI: the rendering pattern that adapts to the capabilities response —
  one UI build serving many deployment shapes.
- Operations: env vars, config files, default behaviours, observability.

## Non-Goals

- Per-tenant SaaS multi-tenancy. Multi-tenancy is a Phase E concern; the
  module toggles here are deployment-scoped, not request-scoped. Reuse later
  with a per-tenant lookup layer.
- Per-token scopes (`entomology:read`, `botany:write`). DES-001 chose
  authorization-at-the-gateway; revisit when there is a real reason to split.
- Dynamic plugin loading (loading a discipline at runtime without a restart).
  Not needed; over-engineered for our deployment cadence.
- Marketplace / third-party discipline crates. The module set is curated.

## Discipline lifecycle (the three states)

A discipline can be in one of three nested states. Each state strictly
contains the next:

```
┌──────────────────────────────────────────────────────────┐
│  compiled-in  — built into the running binary             │
│  ┌──────────────────────────────────────────────────┐    │
│  │  enabled  — registered with the schema, exposed    │    │
│  │  via /graphql and capabilities                     │    │
│  │  ┌────────────────────────────────────────────┐  │    │
│  │  │  has-data  — at least one of its nodes      │  │    │
│  │  │  exists in the catalogue                    │  │    │
│  │  └────────────────────────────────────────────┘  │    │
│  └──────────────────────────────────────────────────┘    │
└──────────────────────────────────────────────────────────┘
```

| State | How to land here | Use case |
|---|---|---|
| Not compiled in | `--no-default-features` | Tiny deployments that genuinely never need this discipline. Smallest binary, smallest attack surface. |
| Compiled in, disabled | Default build + `BMS_DISCIPLINES_DISABLED=entomology` | Preview / staged rollout. Code shipped, schema off. Toggle without redeploy. |
| Enabled, no data | Default + first ETL never ran | Just-installed deployment. Schema exposed, browsing returns empty. |
| Enabled, with data | Default + ETL ran | Normal operating mode. |

The `Query.capabilities` endpoint distinguishes the first two from the last
two: `compiled` and `enabled` are reported, `hasData` is a hint, not a
contract.

## Two layers of toggling

### Layer 1 — Compile-time (cargo features)

Each discipline crate is gated behind a workspace cargo feature on the
`bms-app` crate. The feature pulls in the crate's dependency *and* registers
the discipline at build time.

```toml
# crates/app/Cargo.toml
[features]
default            = ["entomology"]
entomology         = ["dep:bms-entomology"]
# future:
# botany           = ["dep:bms-botany"]
# mycology         = ["dep:bms-mycology"]

[dependencies]
bms-core           = { path = "../core" }
bms-entomology     = { path = "../entomology", optional = true }
# bms-botany       = { path = "../botany",     optional = true }
```

Conditional registration in the app crate:

```rust
// crates/app/src/api/mod.rs
pub fn build_schema(registry: &ModuleRegistry) -> Schema<Query, Mutation, EmptySubscription> {
    let mut builder = Schema::build(Query::default(), Mutation::default(), EmptySubscription);
    builder = bms_core::api::register(builder);
    #[cfg(feature = "entomology")]
    { builder = bms_entomology::api::register(builder); }
    // #[cfg(feature = "botany")]
    // { builder = bms_botany::api::register(builder); }
    builder.finish()
}
```

- **Default build** (`cargo build --release`) includes every discipline
  feature that is `default = [...]`. We ship "everything compiled in" by
  default; deployers explicitly opt out.
- **Core-only build** (`cargo build --release --no-default-features`)
  produces a binary that knows only about core types. Used for minimal
  deployments and as a CI canary that proves no `bms-core` code accidentally
  imports from a discipline crate (the dep direction is enforced by
  `cargo deny` per DES-004's F3-02b, plus the build itself fails if the
  dependency leak exists).
- Adding a discipline = adding one feature line + one `#[cfg(feature = ...)]`
  block in `build_schema`. No surgery on existing crates.

### Layer 2 — Runtime config

Once compiled in, a discipline can still be turned off at startup without a
rebuild:

| Env var | Effect |
|---|---|
| `BMS_DISCIPLINES_ENABLED=entomology,botany` | Whitelist. If set, only the listed disciplines register. Missing disciplines stay compiled-in but inert. |
| `BMS_DISCIPLINES_DISABLED=botany` | Blacklist. Convenience for "default-on minus one". Ignored if `BMS_DISCIPLINES_ENABLED` is set. |
| (neither set) | All compiled-in disciplines register. |

Resolution happens in the `ModuleRegistry` constructed by the app's `main()`
before `build_schema()` runs. A disabled-at-runtime discipline:
- Does *not* register its Query / Mutation fragments.
- Does *not* contribute typed-object extensions (no
  `Species.entomology` field appears in the schema).
- Does *not* register its CLI subcommands (the `app migrate entomology ...`
  group is hidden from `--help`).
- *Does* still link into the binary — it pays binary-size cost but no
  request-time cost.

**Why runtime separation matters**: it lets ops flip a switch without
redeploying. Preview-mode rollouts, incident-response disablement, and
multi-environment binaries (same image, different env) all become trivial.

## Module registry — the single-call contribution surface

Each discipline crate exposes one function that contributes everything the
discipline owns:

```rust
// crates/entomology/src/lib.rs
pub fn module() -> Module {
    Module::new("entomology")
        .display_name("Entomology")
        .description("Insect catalogue — taxa, specimens, collections, identifications")
        .schema(api::register)                 // SchemaBuilder -> SchemaBuilder
        .routes(rest::register)                // axum::Router -> axum::Router
        .cli(cli::register)                    // clap::Command -> clap::Command
        .etl(migrate::register)                // MigrateRegistry -> MigrateRegistry
        .capabilities(capabilities::report)    // -> DisciplineCapability
}
```

The `Module` builder is provided by `bms-core` (the only place where a
discipline-system type can live — disciplines depend on core, never the
reverse). Disciplines call `register` functions to contribute to each
surface; the app collects everything via:

```rust
// crates/app/src/main.rs
let mut registry = ModuleRegistry::new();
registry.add(bms_core::module());
#[cfg(feature = "entomology")]
registry.add(bms_entomology::module());
// #[cfg(feature = "botany")] ...

registry.apply_runtime_filters(env::var("BMS_DISCIPLINES_ENABLED").ok().as_deref(),
                               env::var("BMS_DISCIPLINES_DISABLED").ok().as_deref());

let schema = registry.build_schema();
let router = registry.build_router(schema);
let cli    = registry.build_cli();
```

Adding a discipline becomes one cargo feature + one `module()` function that
contributes its parts. The app's `main` doesn't grow per-discipline branches
beyond the `#[cfg]` lines.

`bms-core` itself contributes as a module (`Module::new("core")` with no
discipline tag) for symmetry, so the same composition machinery handles core
+ disciplines uniformly.

## Capabilities — the UI's discovery contract

A single GraphQL field tells the UI which disciplines and which features
are live in the current deployment. The UI calls it once at app boot.

```graphql
extend type Query {
  capabilities: ServerCapabilities!
}

type ServerCapabilities {
  serverVersion: String!
  apiVersion:    String!                # tracks DES-004 contract version
  disciplines:   [DisciplineCapability!]!
  features:      [FeatureFlag!]!        # global, not discipline-bound
  generatedAt:   DateTime!
}

type DisciplineCapability {
  id:           String!                 # "entomology", "botany"
  displayName:  String!                 # "Entomology"
  description:  String                  # human-readable summary
  compiledIn:   Boolean!                # always true if returned; included for symmetry with future
  enabled:      Boolean!                # runtime status
  hasData:      Boolean!                # at least one entity present in catalogue
  rootQueries:  [String!]!              # ["specimen", "specimenList", "collectionEventList", ...]
  rootMutations:[String!]!
  coreExtensions: [CoreExtensionInfo!]! # which core types this discipline extends
  uiHints:      DisciplineUiHints       # nullable; UI may use or ignore
}

type CoreExtensionInfo {
  coreType:      String!                # "Species", "Person", "Organization"
  extensionField:String!                # "entomology" (always the discipline id)
  extensionType: String!                # "SpeciesEntomologyExt"
}

type DisciplineUiHints {
  icon:          String                 # icon identifier (e.g. "beetle", "leaf")
  primaryColor:  String                 # CSS color hint for nav badge
  navOrder:      Int                    # 0 = first, higher = later
}

type FeatureFlag {
  id:      String!
  enabled: Boolean!
}
```

The reply is small and cheap — no auth required, no rate limit; the UI may
call it on every page load to react to ops toggling a module.

Example response shape (Linbos / Cerambícidos deployment):

```json
{
  "data": {
    "capabilities": {
      "serverVersion": "0.4.0",
      "apiVersion": "1.0",
      "disciplines": [
        {
          "id": "entomology",
          "displayName": "Entomology",
          "description": "Insect catalogue",
          "compiledIn": true,
          "enabled": true,
          "hasData": true,
          "rootQueries": ["specimen", "specimenList", "collectionEvent", "collectionEventList", "locality", "localityList"],
          "rootMutations": [],
          "coreExtensions": [
            {"coreType": "Species", "extensionField": "entomology", "extensionType": "SpeciesEntomologyExt"},
            {"coreType": "Person", "extensionField": "entomology", "extensionType": "PersonEntomologyExt"},
            {"coreType": "Organization", "extensionField": "entomology", "extensionType": "OrganizationEntomologyExt"}
          ],
          "uiHints": {"icon": "beetle", "primaryColor": "#3a9806", "navOrder": 0}
        }
      ],
      "features": [
        {"id": "graphql.subscriptions", "enabled": false},
        {"id": "media.renditions.on_demand", "enabled": true}
      ],
      "generatedAt": "2026-05-21T21:30:00Z"
    }
  }
}
```

A deployment with entomology disabled returns the same shape, with
`disciplines: []` (or with `enabled: false` if compiled-in but turned off —
the UI distinguishes "off" from "absent" purely for the operator's view).

**Why not just rely on schema introspection?** Two reasons:
- Introspection is off in production (DES-004 §12). Capabilities is a
  curated, *public* surface that intentionally doesn't expose the full schema.
- Capabilities can describe *human-facing* metadata (display names, icons,
  ordering) that don't belong in the schema as types.

## Admin UI — one build, many shapes

The admin UI lives in a separate monorepo (per DES-001 v6, TypeScript +
React + Next.js). DES-005 specifies the contract; the UI's own design doc
will specify the rendering implementation. Conceptually:

1. **Bootstrap**: the UI fetches `Query.capabilities` on first load, caches
   the result in a `CapabilitiesContext`.
2. **Module routes**: top-level nav is generated from `capabilities.disciplines`
   in `navOrder`. Routes that target a disabled discipline render a friendly
   "module not available in this deployment" page.
3. **Discipline-aware screens**: a screen that mixes core + discipline data
   (e.g. "species detail with specimens") checks if the relevant discipline
   is enabled before rendering the discipline-specific section. The species
   browse page is core; the specimens panel inside it is conditional.
4. **GraphQL field selection**: components opt into discipline-extension
   fields via fragment composition. A `<SpeciesEntomologyPanel />` includes
   an `entomology { specimens { ... } }` fragment only when entomology is
   enabled — the GraphQL document is dynamic.
5. **Lazy-loaded code**: the React code path for entomology lives in
   `apps/admin-ui/modules/entomology/`. Webpack/Next dynamic-import only
   loads it when the discipline is enabled. Disabling entomology shrinks
   the runtime JS payload too, not just the visible UI.
6. **Capabilities polling**: refresh capabilities on visible navigation (so a
   curator who toggled a module sees the change after a route transition,
   not after a hard reload). Stale-while-revalidate cache.

**The UI never hard-codes "entomology"**. It iterates `disciplines[]` and
renders each via a registered renderer keyed on `id`. Adding a new discipline
in the UI = one registration call + the module's component bundle. Mirrors
the backend's module-registry pattern.

## ETL / CLI surface

`app migrate` is the disposable ETL entrypoint (DES-001 §4). Each discipline
contributes its migrate subcommands via `Module::etl(cli::register)`. With
entomology enabled the help looks like:

```
$ app migrate --help
SUBCOMMANDS:
  core         Migrate generic catalogue records (taxonomy, people, refs)
  entomology   Migrate entomology records (specimens, collections, localities, ...)
```

With entomology disabled at runtime the second group is gone. With
`--no-default-features` it's not even in the binary.

**Dependency between disciplines and core**: discipline migrate subcommands
typically require core data to exist already (entomology specimens need taxa
to attach to). The order is enforced by the CLI itself, not by config —
`app migrate entomology specimens` fails with a clear error if the taxon
catalogue is empty.

## Observability — module-aware tagging

Every span and metric emitted by a discipline carries a stable resource
attribute `bms.discipline` (`entomology`, `core`). Dashboards segment
naturally:

- `http.server.request.duration{bms.discipline=entomology}` — entomology API
  load distinct from core.
- `bms.cypher.query.duration{bms.discipline=entomology}` — likewise.
- Logs include `bms.discipline` in the structured record.

The attribute is added by the dispatcher middleware after the request is
routed to the resolver, so it accurately reflects which discipline's code is
running, not which top-level field was hit. (`Species.entomology.specimens`
counts as `entomology`, not `core`.)

## Build / CI matrix

Per the cargo-feature design, three build configurations must pass on every PR:

| Config | Cmd | What it proves |
|---|---|---|
| Default | `cargo build --release` | Real production build |
| Core-only | `cargo build --release --no-default-features` | `bms-core` is genuinely standalone — no accidental dependency leaks from entomology |
| All features | `cargo build --release --all-features` | All compiled-in disciplines build together (rare divergence catcher) |

`cargo test --no-default-features` runs the core-only test suite. Each
discipline crate has its own `cargo test -p bms-entomology` job too.

GitHub Actions matrix:

```yaml
strategy:
  matrix:
    config:
      - default
      - core-only          # cargo build --no-default-features
      - all-features       # cargo build --all-features
```

The core-only job is the dep-direction guard. If anyone accidentally adds
`use bms_entomology::...` inside `bms-core`, that job fails before merge.

## Open Questions

### Open Question 1 — Schema persisted-query versioning when modules toggle

Persisted-query (a.k.a. trusted-document) flows hash the query at deploy
time. If an operator toggles a discipline off, previously-persisted queries
referencing its fields silently break. Not a v1 concern (no persisted-query
flow yet), but worth flagging: capabilities should be checked by the client
before sending hashed queries, or the persisted-query store should be
re-validated against the schema after a module-toggle event.

### Open Question 2 — Per-discipline storage isolation

A more aggressive interpretation of module separation: each discipline gets
its own Neo4j database (or its own labelled subgraph) so deleting the
discipline removes the data atomically. Currently we share one database and
namespace via labels (DES-002 principle 7). Revisit if a deployment ever
genuinely wants to wipe a discipline cleanly without a labelled DELETE
sweep.

### Open Question 3 — Module dependency graph

`bms-entomology` depends on `bms-core` (locked). What if a future
`bms-genomics` depends on both `bms-core` and `bms-entomology` (linking
sequencing data to specimens)? The current model assumes a flat
core-↔-disciplines fan. A real DAG would change:

- Compile-time: `genomics` requires `entomology`. Cargo handles it.
- Runtime: enabling `genomics` while `entomology` is disabled must
  refuse-with-clear-error at startup.

Not v1. Document if the case appears.

### Open Question 4 — UI bundle delivery for compiled-out modules

When a discipline is compiled out of the backend but its UI bundle is
present in the deployed admin UI, the bundle just sits unused. Fine.
Reverse direction (backend has it, UI doesn't) is a real bug — the
capabilities API will report the discipline as enabled, but the UI can't
render it. The UI must check both `capabilities.disciplines[].id` and the
locally-installed module-renderer registry and render a graceful "module
backend present but UI bundle missing" panel for the mismatch. Recommend
treating capabilities as the source of truth and shipping UI bundles for
every enabled discipline in the deployment.

## Build path / slicing

Implementation of DES-005 can land before any UI work — the backend pieces
stand on their own, and the capabilities endpoint is consumable by `curl`
the moment it ships.

| Slice | Scope |
|---|---|
| `EPIC001-F3-09` | **Module registry + cargo features.** Introduce `Module`, `ModuleRegistry`, `build_schema/router/cli` in `bms-core`. Move entomology registration through the registry. Add the `entomology` cargo feature. CI matrix updated. No UI impact yet — entomology still default-on, schema unchanged. |
| `EPIC001-F3-10` | **Runtime toggling via env.** `BMS_DISCIPLINES_ENABLED` / `_DISABLED` parsing; verify a disabled-at-runtime discipline disappears from the schema and from `app migrate --help`. Integration test toggles entomology off, confirms `specimenList` is absent from introspection. |
| `EPIC001-F3-11` | **`Query.capabilities` endpoint.** Implement the schema above; each module contributes its `DisciplineCapability` via the registry. Public (no auth). `hasData` checks the graph cheaply (one COUNT per discipline). |
| `EPIC001-F3-12` | **Observability — discipline tagging.** `bms.discipline` resource attribute on spans/metrics/logs. Dashboard examples in `docs/ops/observability-cookbook.md`. |
| `EPIC001-F3-13` | **Admin-UI integration (separate repo).** `CapabilitiesContext`, dynamic nav, lazy-loaded module bundles, graceful "module not available" page. Owned by the UI repo; tracked here for cross-repo coordination. |

## Related Documents

- [DES-001 — Foundational Architecture](DES-001-foundational-architecture.md)
  (§3 modular monolith — this doc operationalises the module boundary)
- [DES-002 — Graph Data Model](DES-002-graph-data-model.md)
  (principle 7 namespacing — the data-layer counterpart to module toggling)
- [DES-004 — API Surface Design](DES-004-api-surface-design.md)
  (§2 cross-crate composition; DES-005 explains how those compositions
  become runtime-toggleable; DES-004 v6 will pick up a cross-reference)
