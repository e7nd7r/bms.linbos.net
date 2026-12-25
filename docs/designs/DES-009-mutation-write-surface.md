---
title: "DES-009: Mutation / Write Surface (Phase C — Catalogue Writes)"
date: 2026-07-11
status: draft
iteration: 1
author: Esteban Dorador
tags: [design, bms, api, graphql, mutations, writes, phase-c, epic002, f5]
priority: high
related_adrs: []
related_designs: [DES-001, DES-002, DES-004, DES-007, DES-008]
changelog:
  - 2026-07-11 (v1): Initial draft. Defines the GraphQL write surface for the
    catalogue core entities — taxa (all ranks), specimens, collection events —
    applying the mutation conventions DES-004 §2/§7 established (cross-crate
    `MergedObject` roots, `<Type>Input`, one-transaction-per-mutation,
    idempotency key) to concrete entities for the first time beyond
    `mergeOrganizations`. Uniform rank-agnostic taxon creation; species
    richness modelled as incremental edge mutations; hard single-entity delete.
---

# DES-009: Mutation / Write Surface (Phase C — Catalogue Writes)

## Overview

This design defines the GraphQL **write surface** for the BMS catalogue: the
create / update / delete mutations for **taxa** (all fifteen ranks),
**specimens**, and **collection events**, plus the incremental **edge
mutations** that attach a taxon's richer relationships (synonymy, distribution,
project membership) and a specimen's provenance (determinations, preparers,
depository).

It is a **sub-design of [DES-004](DES-004-api-surface-design.md)**, sibling to
[DES-007](DES-007-authentication-authorization.md) (auth) and
[DES-008](DES-008-multi-modal-media.md) (media). DES-004 §2/§7 established the
mutation *conventions* — cross-crate `MergedObject` roots, `<Type>Input`
naming, one explicit transaction per mutation, mandatory idempotency key on
creates — but shipped the first vertical slice read-only and deferred every
domain mutation. This design applies those conventions to concrete entities for
the first time beyond `mergeOrganizations` (DES-004 §17 is the read
worked-example; **this document is the write worked-example**), and owns the
build path for the writes feature (EPIC002-F5).

## Goals

1. A **uniform taxon-creation path** across all fifteen ranks. Node creation is
   rank-agnostic: rank differences are *validation rules*, not distinct
   mutations or input types.
2. Model a species' extra richness as **incremental edge mutations**, not a fat
   creation payload — matching the graph (the richness is edges, not columns)
   and DES-004 §7's "separate mutations, no cross-mutation atomicity" stance.
3. Cover the **specimen** and **collection-event** write paths (entomology
   crate), including their edges to taxon / event / organisation / agents /
   locality / determination.
4. Lock **write conventions** reusable by every future entity: patch semantics,
   idempotency, audit-by-stamp, delete semantics, validation-error codes.

## Non-Goals

- **Read surface for `Area` / `Project`.** Distribution (`OCCURS_IN`) and
  project (`IN_PROJECT`) edge mutations are *designed* here but flagged
  **blocked-on-read**: they cannot be exercised until those entities gain a
  query surface (a separate slice).
- **Bulk / multi-entity transactional writes.** DES-004 §7 defers
  cross-mutation atomicity; every mutation here is single-entity. There is no
  bulk delete.
- **Media writes.** Owned by DES-008; shipped in F4-01
  (`POST /v1/media` + `create_image`).
- **User / auth mutations.** Owned by DES-007 (`createUser`, `updateUserRole`,
  `setUserStatus`).

---

## Problem Analysis

The catalogue is **read-complete but write-empty** for its core entities. After
EPIC002 F1–F4, the only mutations in the schema are `mergeOrganizations`
(DES-004 §17 / F3-06) and the DES-007 user-management trio. Curators cannot,
through the API:

- register a newly described taxon or correct an existing name,
- catalogue a specimen or record its identification,
- record a collecting event.

### Why the naive taxon designs fail

A migrated `:Taxon` node has the **same seven scalar fields at every rank**
(`taxon.rs` / `Species` struct): `taxonId`, `taxonCode`, `scientificName`,
`canonicalName`, `authorship` (`nameAuthorship`), `rank`, `status`. A Genus row
and a Species row are structurally identical — `rank` differs and a sub-label
differs (`:Taxon:Genus` vs `:Taxon:Species`).

What makes a species "heavier" than a genus is **entirely in its edges**, none
of which higher ranks carry:

| Species richness | Edge | Direction | Count in graph |
|---|---|---|---|
| Synonymy | `SYNONYM_OF` | synonym → accepted | 558 |
| Distribution | `OCCURS_IN` | species → `:Area` | 6 007 |
| Project scoping | `IN_PROJECT` | species → `:Project` | 4 627 |
| Depictions | `DEPICTED_IN` | `:Media` → taxon | 1 493 |
| Identifications | `OF_TAXON` | `:Determination` → taxon | 20 099 |

Two tempting shapes are therefore **wrong**:

- **A `create<Rank>` mutation per rank** (fifteen near-identical mutations) —
  duplicates one code path fifteen times to express a `rank` enum value.
- **One fat `CreateTaxonInput` with species-only fields** (`synonymOf`,
  `occursIn`, `projects` …) nullable for every higher rank — encodes edges as
  creation columns, contradicting the graph and DES-004 §7.

The data model points at a third shape: **uniform node creation, richness via
edges** (chosen below).

---

## Architecture Patterns Analysis

### Pattern A: One mutation per rank (`createGenus`, `createSpecies`, …)

> **DISCARDED**: Fifteen mutations and fifteen `<Rank>Input` types for what is
> one node shape distinguished by a `rank` enum. The only per-rank difference
> is validation, which does not warrant a type explosion. Every future rank
> tweak touches fifteen resolvers.

### Pattern B: Single fat `CreateTaxonInput` carrying edge fields

> **DISCARDED**: Embeds `synonymOf` / `occursIn` / `projectIds` as nullable
> creation columns. Contradicts the graph (these are relationships, not node
> properties) and DES-004 §7 (writes are single-entity; edges accrete via
> separate mutations). Makes the create payload lie about a genus's shape.

### Pattern C: Uniform node creation + incremental edge mutations (CHOSEN)

One `createTaxon(input)` for all ranks; the input carries only the seven
node scalars plus `parentId`. Species richness is added afterward, each edge
its own small, idempotent mutation (`addSynonym`, `setTaxonDistribution`,
`linkTaxonProject`). This mirrors the graph one-to-one, keeps every write
small and replayable, and makes "register a genus" and "register a species"
the *same* resolver — the species just receives more follow-up edge calls.

---

## Chosen Approach

Three entity write surfaces, split across crates exactly as the read surface
is (DES-004 §2 `MergedObject` composition):

| Surface | Crate | Root fragment |
|---|---|---|
| Taxon (all ranks) + taxon edges | `bms-core` | `CoreMutation` |
| Specimen + specimen edges | `bms-entomology` | `EntomologyMutation` |
| Collection event + event edges | `bms-entomology` | `EntomologyMutation` |

```
                       Mutation (bms-app root, MergedObject)
                      /                                      \
             CoreMutation                              EntomologyMutation
            /     |       \                            /        |         \
  PeopleMutation  TaxonMutation  (…)         SpecimenMutation  EventMutation (…)
   merge/user…    createTaxon                createSpecimen    createCollectionEvent
                  updateTaxon                updateSpecimen    updateCollectionEvent
                  deleteTaxon                deleteSpecimen    deleteCollectionEvent
                  updateTaxonCode            + edge mutations  + edge mutations
                  addSynonym / …
```

Every mutation:

- runs in **one explicit transaction** opened by the resolver (DES-004 §7 /
  the F3-06 `graph.start_txn()` pattern), committed on success, rolled back on
  error;
- **creates** require an `idempotencyKey: String!` recorded via the F3-06
  `:IdempotencyKey` machinery so retries are safe; **updates/deletes** are
  naturally idempotent by `id` and take no key;
- is **audit-stamped** (`createdBy`/`updatedBy` = caller's `userId`,
  `createdAt`/`updatedAt` = `datetime()`) per DES-002.002;
- is guarded **EDITOR+** (curator writes) — including the destructive
  `deleteTaxon` and the `update…Code` renames. Curators own the catalogue end
  to end; safety comes from the orphan guards below, not role separation.

---

## Mutation Catalogue

Naming follows DES-004 §2: verbs `create` / `update` / `delete` / `set` /
`add` / `remove` / `link` / `unlink` / `merge`; inputs `<Type>Input`; IDs
type-prefixed (`taxon_…`, `specimen_…`); enums SCREAMING_SNAKE. Update inputs
use `MaybeUndefined<T>` tri-state (omitted = unchanged, null = clear, value =
set).

### Core — Taxon (`bms-core`)

```graphql
type Mutation {
  # --- node lifecycle (uniform across all 15 ranks) ---
  createTaxon(input: CreateTaxonInput!): Taxon!            # EDITOR+, idempotent
  updateTaxon(id: ID!, input: UpdateTaxonInput!): Taxon!   # EDITOR+
  deleteTaxon(id: ID!): DeleteResult!                      # EDITOR+ (guarded by TAXON_IN_USE)

  # --- researcher code (own uniqueness/authz story, DES-004 §2) ---
  updateTaxonCode(id: ID!, newCode: String!): Taxon!       # EDITOR+

  # --- synonymy (keeps status + SYNONYM_OF edge consistent) ---
  addSynonym(acceptedId: ID!, synonymId: ID!): Taxon!      # EDITOR+
  removeSynonym(synonymId: ID!): Taxon!                    # EDITOR+

  # --- distribution / projects (BLOCKED-ON-READ: Area/Project unexposed) ---
  setTaxonDistribution(taxonId: ID!, areaIds: [ID!]!): Taxon!   # EDITOR+
  linkTaxonProject(taxonId: ID!, projectId: ID!): Taxon!        # EDITOR+
  unlinkTaxonProject(taxonId: ID!, projectId: ID!): Taxon!      # EDITOR+
}

input CreateTaxonInput {
  rank: TaxonRank!
  taxonCode: String!                 # curator-defined, unique per label
  scientificName: String!
  canonicalName: String
  authorship: String
  parentId: ID                       # HAS_PARENT — required for all but KINGDOM
  status: TaxonomicStatus = ACCEPTED
  idempotencyKey: String!
}

input UpdateTaxonInput {
  scientificName: String            # value = set
  canonicalName: MaybeUndefined     # omitted = keep, null = clear, value = set
  authorship: MaybeUndefined
  parentId: MaybeUndefined          # reparent; validated (rank order, no cycle)
  rank: TaxonRank                    # allowed; rewrites sub-label, re-validates parent + children
}
```

`taxonCode` and `status` are intentionally **absent** from `UpdateTaxonInput`:
code goes through `updateTaxonCode`; status is a consequence of synonymy and is
flipped only by `addSynonym` / `removeSynonym` (a taxon cannot be `SYNONYM`
without a `SYNONYM_OF` edge to point at).

### Entomology — Specimen (`bms-entomology`)

```graphql
type Mutation {
  createSpecimen(input: CreateSpecimenInput!): Specimen!            # EDITOR+, idempotent
  updateSpecimen(id: ID!, input: UpdateSpecimenInput!): Specimen!   # EDITOR+
  deleteSpecimen(id: ID!): DeleteResult!                           # EDITOR+
  updateSpecimenCode(id: ID!, newCode: String!): Specimen!         # EDITOR+

  # --- provenance edges ---
  addDetermination(input: AddDeterminationInput!): Specimen!       # EDITOR+  (HAS_DETERMINATION + OF_TAXON + DETERMINED_BY)
  setCurrentDetermination(specimenId: ID!, determinationId: ID!): Specimen!
  setSpecimenPreparers(specimenId: ID!, agentIds: [ID!]!): Specimen!   # PREPARED_BY
  setSpecimenDepository(specimenId: ID!, organizationId: ID): Specimen! # DEPOSITED_AT
}

input CreateSpecimenInput {
  specimenCode: String!
  collectionEventId: ID!             # FROM_COLLECTION — required
  depositoryId: ID                   # DEPOSITED_AT
  preparedByIds: [ID!]               # PREPARED_BY (agents)
  initialDetermination: AddDeterminationInput  # optional first ID at intake
  idempotencyKey: String!
}
```

A specimen is typically catalogued *with* an initial identification, so
`createSpecimen` accepts an optional inline `initialDetermination`; subsequent
re-identifications use `addDetermination`. A determination bundles the taxon
(`OF_TAXON`) and the determiner agent (`DETERMINED_BY`).

### Entomology — Collection Event (`bms-entomology`)

```graphql
type Mutation {
  createCollectionEvent(input: CreateCollectionEventInput!): CollectionEvent!   # EDITOR+, idempotent
  updateCollectionEvent(id: ID!, input: UpdateCollectionEventInput!): CollectionEvent!
  deleteCollectionEvent(id: ID!): DeleteResult!                                # EDITOR+ (guarded — see below)
  updateCollectionCode(id: ID!, newCode: String!): CollectionEvent!
  setEventCollectors(eventId: ID!, agentIds: [ID!]!): CollectionEvent!         # COLLECTED_BY
}

input CreateCollectionEventInput {
  collectionCode: String!
  localityId: ID!                    # AT_LOCALITY — required
  collectedByIds: [ID!]              # COLLECTED_BY (agents)
  eventDate: Date
  idempotencyKey: String!
}
```

---

## Delete Semantics

**Hard delete, single-entity, no bulk** (decided). Each `delete<Entity>`
`DETACH DELETE`s exactly one node inside its transaction and returns a
`DeleteResult { deletedId: ID!, detachedEdges: Int! }`.

Because delete is destructive and the graph has no cascade, each delete is
**guarded against orphaning**:

| Entity | Refusal condition | Error |
|---|---|---|
| `deleteTaxon` | has children (`HAS_PARENT`), determinations (`OF_TAXON`), or depictions | `TAXON_IN_USE` |
| `deleteCollectionEvent` | has specimens (`FROM_COLLECTION`) | `EVENT_HAS_SPECIMENS` |
| `deleteSpecimen` | none — its determinations/notes are owned and detach-deleted with it | — |

A refused delete returns the blocking count so the curator knows what to clear
first. There is deliberately **no bulk/cascade delete** in v1 — clearing a
subtree is the client's job, one mutation at a time.

---

## Validation — the rank ladder

The single per-rank concern is **parentage**. `createTaxon` / `updateTaxon`
enforce, in the resolver (not the schema):

1. `parentId` is required unless `rank == KINGDOM`.
2. The parent's rank must sit **strictly above** the child's on the Linnaean
   ladder (`Kingdom < Subkingdom < … < Genus < Subgenus < Species`). Skipping
   levels is permitted (a Species directly under a Genus with no Subgenus is
   common); inverting or repeating is not.
3. Reparenting (`updateTaxon.parentId`) additionally rejects a parent that is
   the node itself or one of its descendants (**no cycles**).
4. `(label, taxonCode)` uniqueness → `DUPLICATE_CODE` on collision.
5. **Rank change** (`updateTaxon.rank`) re-runs rule 2 against *both* sides —
   the existing parent must still sit above the new rank, and every existing
   child must still sit below it (`INVALID_PARENT_RANK` if either breaks) — then
   rewrites the sub-label (`REMOVE n:Species SET n:Genus`) inside the same
   transaction. This is the one mutation that mutates a label, not just
   properties.

The ladder ordering is a single ordered list derived from `TaxonRank`; the
"strictly above / below" checks are one comparison each, shared by create,
reparent, and rank-change.

---

## Transactions, Idempotency & Audit

Reuses the F3-06 machinery verbatim:

- **Transaction** — resolver opens `graph.start_txn()`, threads the `Txn`
  handle into the repository write, commits on `Ok`, rolls back on `Err`
  (DES-004 §7). Repositories take an injected `Txn` on writes (DES-001 §5).
- **Idempotency** — create mutations require `idempotencyKey`. The resolver
  looks up `:IdempotencyKey` (F3-06 `IdempotencyRepo`): replay returns the
  stored result; same key + different payload → `IDEMPOTENCY_CONFLICT` (409).
- **Audit** — every write stamps `createdBy`/`updatedBy` = caller `userId`,
  `createdAt`/`updatedAt` = `datetime()` (DES-002.002 audit subgraph).

---

## Error Codes (additions to DES-004 §18)

| Code | HTTP | Scope | Meaning |
|---|---|---|---|
| `DUPLICATE_CODE` | 409 | field | `(label, code)` uniqueness violated on create / code-update |
| `INVALID_PARENT_RANK` | 422 | field | Parent's rank does not sit above the child's on the ladder |
| `PARENT_REQUIRED` | 422 | field | Non-`KINGDOM` taxon created/updated without a parent |
| `REPARENT_CYCLE` | 422 | field | Reparent target is the node itself or a descendant |
| `TAXON_IN_USE` | 409 | operation | `deleteTaxon` refused — children / determinations / depictions exist |
| `EVENT_HAS_SPECIMENS` | 409 | operation | `deleteCollectionEvent` refused — specimens reference it |
| `PARENT_NOT_FOUND` / `TAXON_NOT_FOUND` / `EVENT_NOT_FOUND` | 404 | field | Referenced node missing |

(`IDEMPOTENCY_CONFLICT`, `CANNOT_MERGE_SELF`, `NOT_FOUND` already exist from
F3-06.)

---

## Implementation Structure

Mirrors the read surface layout. Per crate:

- `api/graphql/<entity>.rs` — the `<Entity>Mutation` fragment (`#[Object]`),
  input types, guards, ID prefix stitch/unstitch, error mapping.
- `repositories/<entity>.rs` — `Txn`-taking write methods
  (`create`, `update`, `delete`, edge writes) returning domain types.
- `api/mutation.rs` (new per crate) — `CoreMutation` / `EntomologyMutation`
  `MergedObject` fragments; merged into the app-root `Mutation`.

The `DeleteResult`, `MaybeUndefined` conventions, and the rank-ladder
comparator live in `bms-core` and are re-exported for entomology.

---

## File Structure

```
crates/core/src/
  api/graphql/
    mutation.rs        (new) CoreMutation MergedObject fragment
    taxon.rs           (+)   TaxonMutation, Create/UpdateTaxonInput, synonymy, edges
    common.rs          (+)   DeleteResult, rank-ladder comparator
  repositories/taxon.rs      (+)   create/update/delete + edge writes (Txn)

crates/entomology/src/
  api/graphql/
    mutation.rs        (new) EntomologyMutation MergedObject fragment
    specimen.rs        (+)   SpecimenMutation, inputs, determination/edges
    collection_event.rs (+)  EventMutation, inputs, collector edges
  repositories/…             (+)   write methods (Txn)

crates/app/src/api/mod.rs    (+)   Mutation(CoreMutation, EntomologyMutation)
```

---

## Implementation Plan (build path — EPIC002-F5)

Each slice is independently deliverable, validated live, committed + PR'd
(per the per-slice workflow).

### F5-01 — Taxon node lifecycle
1. `createTaxon` + `updateTaxon` + `updateTaxonCode` + rank-ladder validation.
2. `deleteTaxon` with `TAXON_IN_USE` guard.
3. `CoreMutation` fragment; merge into root `Mutation`.
4. `DeleteResult`, `MaybeUndefined` conventions, error codes.

### F5-02 — Taxon synonymy
1. `addSynonym` / `removeSynonym` (status + `SYNONYM_OF` kept consistent).

### F5-03 — Collection event writes
1. `createCollectionEvent` / `updateCollectionEvent` / `deleteCollectionEvent`
   (`EVENT_HAS_SPECIMENS` guard) / `updateCollectionCode`.
2. `setEventCollectors`.
3. `EntomologyMutation` fragment; merge into root.

### F5-04 — Specimen writes + determinations
1. `createSpecimen` (with optional `initialDetermination`) / `updateSpecimen` /
   `deleteSpecimen` / `updateSpecimenCode`.
2. `addDetermination` / `setCurrentDetermination`.
3. `setSpecimenPreparers` / `setSpecimenDepository`.

### F5-05 — Distribution & projects **(blocked-on-read)**
1. **Blocker**: `Area` + `Project` need a read surface first (their own slice).
2. `setTaxonDistribution`, `linkTaxonProject`, `unlinkTaxonProject`.

---

## Open Questions

1. **`updateTaxon.rank` — allow rank change?** DECIDED: **Allow, fully
   validated.** `updateTaxon` may change rank; the resolver re-validates the
   existing parent *and* every child against the new rank (validation rule 5)
   and rewrites the `:Taxon` sub-label within the same transaction. Curators
   correct rank mistakes in place rather than delete-and-recreate. It is the
   only mutation that mutates a label — treated as the riskiest write and
   validated accordingly.
2. **Researcher code on create — required or server-generated?** DECIDED:
   **Required (curator-supplied).** `taxonCode` / `specimenCode` /
   `collectionCode` are mandatory on create, `DUPLICATE_CODE` on collision.
   Matches DES-004 §2 (curator-defined bookkeeping) and the migrated data
   (every row carries a code). A server-generated fallback can be added later
   without breaking the input (making a required field optional is
   non-breaking).
3. **Destructive / rename authz — ADMIN or EDITOR?** DECIDED: **All EDITOR+.**
   Every catalogue write, including `deleteTaxon` and the `update…Code`
   renames, is `EDITOR+`. Curators own the catalogue end to end; safety comes
   from the orphan guards (`TAXON_IN_USE`, `EVENT_HAS_SPECIMENS`), not role
   separation. ADMIN remains reserved for user management (DES-007).

---

## Related Documents

- [DES-004 — API Surface Design](DES-004-api-surface-design.md) — base design;
  §2 (conventions, `MergedObject` composition), §7 (transactions, idempotency),
  §17 (read worked-example), §18 (error-code seed list).
- [DES-007 — Authentication & Authorization](DES-007-authentication-authorization.md)
  — role guards (`editor()`, `admin()`), user-management mutations.
- [DES-008 — Multi-Modal Media](DES-008-multi-modal-media.md) — media writes
  (out of scope here).
- [DES-002.002 — User & Audit Subgraph](DES-002.002-user-and-audit-subgraph.md)
  — audit-by-stamp fields.
