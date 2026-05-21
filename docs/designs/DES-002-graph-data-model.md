---
title: "DES-002: Graph Data Model"
date: 2026-05-18
status: in-progress
iteration: 7
author: Esteban Dorador
tags: [design, bms, data-model, neo4j, taxonomy, nomenclature, people, migration]
priority: high
related_adrs: []
related_designs: [DES-001, DES-003]
changelog:
  - 2026-05-18 (v1): Split out of DES-001 as the authoritative, living data-model
    document. Carries all model decisions to date (Taxonomy ✅, People ✅, Projects ✅,
    Auth non-goal; Species/Nomenclature, Collections, Specimens, Localities/Distribution,
    References, Media at 🟡/⬜) and the data-model open questions.
  - 2026-05-18 (v2): Media file-management & watermarking extracted to its own feature
    design **DES-003**. Media concern here keeps only the `:Image` graph model; DM-Q6
    relocated to DES-003.
  - 2026-05-19 (v3): DM-Q5 **resolved** and DM-Q1 **revised & resolved**, grounded in a
    legacy-codebase investigation (references are display-only bibliography, species +
    specimen only, no protologue/authorship link). New cross-cutting principle 6
    (structured people vs. parsed authorship). References concern → ✅ (Phase-B scope):
    verbatim author strings; `AUTHORED_BY`/`EDITED_BY`/`NAME_PUBLISHED_IN`/
    `NAME_AUTHORED_BY` schema-defined but ETL-deferred to a post-Phase-B authorship
    enrichment. DM-Q8 opened for that enrichment. Media concern → ✅ (Phase-B scope)
    after a parallel `_images` investigation (thin table, species-only FK, `_Authors`
    photographer FK, originals-only; `DEPICTS→:Specimen` schema-only/ETL-unpopulated;
    editorial metadata absent → DM-Q9). DES-003 → v2 (watermark de-scoped, client-side
    branding). Added deferred-direction **notes** (not decisions) for synonym/validity
    (validity = no outgoing `:SYNONYM_OF`; derived `status`; no-chains invariant) and a
    generic `:Area {scheme}` distribution + Distribution-core / Locality-entomology split
    — concrete answers expected at Phase-B migration implementation.
  - 2026-05-19 (v4): **Status → in-progress** (officially the living doc — iterates as
    Phase-B ETL surfaces gaps). New cross-cutting **principle 7** (core generic &
    unprefixed; extension entities domain-namespaced — `:Specimen:Entomology`, GraphQL
    `EntomologyX`, domain-scoped `legacyKey`) so future domains (e.g. ornithology) coexist.
  - 2026-05-20 (v5): **Localities & Distribution v3-direction notes promoted** to firm
    decisions at Phase-B implementation time: concern **split** (Distribution → core ✅;
    Localities → entomology ✅, first **principle-7 namespacing applied** as
    `:Locality:Entomology`); generic `:Area {scheme, code, name, legacyKey}` +
    `(:Area)-[:WITHIN]->(:Area)` hierarchy; **DM-Q7 resolved** (Phase B maps
    `_specie.Distribution` CSV → `:Area {scheme:"linbos-mx-state"}` verbatim).
    **ISO 3166-1 (MX) + ISO 3166-2:MX crosswalks implemented in the same slice** as
    additive curated reference data: each verbatim state gets `[:SAME_AS]` to its ISO
    subdivision, every ISO state `[:WITHIN]` the ISO country. Biogeographic / ecoregion
    / other-country schemes remain deferred enrichment. **Geometry** (Natural Earth
    1:10m, public-domain CC0, bundled under `crates/app/data/`) attached to the ISO
    nodes — `geometryGeojson` string + Neo4j-native `centroid` point + bbox. Verbatim
    and other-scheme `:Area`s reach geometry via `[:SAME_AS]` traversal — no copy.
  - 2026-05-20 (v6): **Entomology trio decided** (Collections / Specimens / Determinations
    all → entomology ✅ Phase-B scope), principle-7 namespacing extended
    (`:CollectionEvent:Entomology`, `:Specimen:Entomology`, `:Determination:Entomology`,
    `:Note:Entomology`). Shared `PersonnelLookup` resolves heterogeneous legacy
    attribution FKs (id-string OR ShortName) for `COLLECTED_BY` / `PREPARED_BY` /
    `DETERMINED_BY`. Locality island un-orphaned (every legacy collection wired via
    `AT_LOCALITY`). `:Determination` event nodes replace `_specimen.DeterminedBy/
    DateDetermined` + `_dethistory` with one uniform history (current per-specimen +
    historical per-`_dethistory` row). 9-concern pipeline end-to-end PASS.
  - 2026-05-20 (v7): **Media bytes implemented** (DES-003 v3 + v4 realised). `_images` →
    `:Image` core nodes with `objectKey` / `mime` / `bytes` / `checksum` / `notes` /
    `legacyFilename`; `(:Image)-[:DEPICTS]->(:Species)` (legacy attaches at species
    level only) and `(:Image)-[:PHOTOGRAPHED_BY]->(:Person)` (folded-in `_Authors`).
    S3 keys use the **surrogate ULID** (`originals/<imageId>.<ext>`), preserved across
    re-runs so URLs are stable — keeps the eventual API/Stage-2 cutover URL-stable.
    `DEPICTS→:Specimen` remains schema-only/ETL-unpopulated (zero legacy specimen
    images, verified). Width/height deferred (no image-decode dep in Phase B).
    **10-concern pipeline end-to-end PASS — Phase-B ETL for the legacy catalog is
    complete.** Remaining beyond Phase B: Phase-C API (DES-001).
---

# DES-002: Graph Data Model

## Overview

This is the **authoritative, living specification of the Neo4j property-graph data model**
for `bms.linbos.net`. It is split out of [DES-001](DES-001-foundational-architecture.md)
(foundational architecture) so it can **iterate in parallel with the migration ETL**: the
build order is *scaffold → migration + data model → API → admin UI*, and the API is not
implemented until the model migration is fully validated. Expect this document to change as
concerns are detailed and the `app migrate` validation harness surfaces reality.

DES-001 owns: system topology, the modular monolith, axum/GraphQL/REST, cutover strategy,
build sequencing. DES-002 (here) owns: nodes, relationships, properties, constraints,
per-concern sub-models, the rank vocabulary, and the legacy→graph mapping.

Maturity legend: **✅ Decided** · **🟡 Principle set, detail pending** · **⬜ Scoped only**.

---

## Cross-Cutting Modeling Principles

Hold for **every** concern:

1. **Surrogate identity.** Every node gets a stable `*Id` (ULID) key + unique constraint.
   Legacy codes/names (`SpeciesCode`, `ShortName`, taxon name strings) are kept as
   **indexed business-key properties** (`legacyKey`, `legacySource`) for ETL mapping and
   external references — never the primary key. Removes the rename-cascade problem.
2. **Three-bucket rule for legacy columns.**
   - *Intrinsic scalar* → **property on the node**.
   - *Is itself an entity* (citation, image, place, project, person) → **related node via
     an edge**, never a column.
   - *Count / rollup* (`NumberImages`, …) → **derived at read time**, never stored.
3. **Roles are relationships, not node types.** A person is a collector/determiner/
   photographer by virtue of an edge. Where a role carries data (a determination has a
   date), it becomes an **event node**, not a bare edge.
4. **Legacy extensibility carry-over.** `Custom1..3`, `jsondata`, `AuxiliaryFields` are not
   reproduced as designed schema. Real fields → typed properties; the freeform remainder →
   one `legacyExtra` blob property, flagged for post-migration rationalization.
5. **Provenance on every node.** `createdAt`, `updatedAt`, `updatedBy` (a **string** — JWT
   `sub` or configured actor; no `:User` entity), plus `legacyKey`/`legacySource`.
6. **Structured people vs. parsed authorship.** *Structured* legacy people — `_personnel`
   (FK attribution: collectors/determiners/preparators) and `_Authors` (photographers) —
   migrate to `:Person`/`:Group` in **Phase B** (tractable, FK-driven identity). *Parsed*
   authorship — nomenclatural author strings (`nameAuthorship`/`SpeciesAuthor`) and
   reference author strings (`_reference.Author`/`Editor`) — is kept **verbatim only** in
   Phase B; turning it into `:Person` + authored/published edges is a coherent **later
   enrichment** (schema-defined, ETL-deferred). Verbatim retention makes the deferral
   **lossless** and **Phase-C parity-safe** (legacy displays the verbatim string, not
   author pages). Two genuinely different use cases — do not conflate them.
7. **Core is generic & unprefixed; extension entities are domain-namespaced.** Core
   labels/types (`:Taxon`, `:Person`, `:Group`, `:Organization`, `:Project`, `:Image`,
   `:Reference`, `:Area`) are the shared backbone — deliberately global, never prefixed.
   Every **extension-domain** entity is namespaced so future domains coexist (e.g.
   ornithology specimens alongside entomology): **Neo4j** multi-label
   `(:Specimen:Entomology)` — generic label + domain label, mirroring `(:Taxon:<Rank>)`;
   **GraphQL** prefixed concrete type `EntomologySpecimen`, optionally `implements` a
   shared interface, mirroring `Agent`; **Rust** one crate per domain (`bms-entomology`,
   future `bms-ornithology`), each one-way → `core`. Surrogate **ULID identity stays
   globally unique** (principle 1), but **`legacyKey`/`legacySource` uniqueness is scoped
   to the domain label** (cross-domain legacy-code collisions are legitimate). Relationship
   types stay generic where semantically shared (domain implied by the namespaced
   endpoints); namespace a rel type only if genuinely domain-specific.

---

## Module map

Two code modules (crates), **one-way dependency** `entomology` → `core`. Neo4j is a single
physical graph — this split is a code/API/ownership boundary, not DB-enforced (see DES-001
Architecture).

| Concern | Module | Status |
|---|---|---|
| Taxonomy & nomenclature | core | ✅ (taxonomy) / 🟡 (nomenclature) |
| People / Agents | core | ✅ |
| Projects & multi-site scoping | core | ✅ (concept) |
| Media / Images | core | ✅ (Phase-B scope) |
| References / Bibliography | core | ✅ (Phase-B scope) |
| Distribution | core | ✅ (Phase-B scope) |
| Localities | entomology | ✅ (Phase-B scope; first principle-7 namespacing applied) |
| Collections / collecting events | entomology | ✅ (Phase-B scope) |
| Specimens | entomology | ✅ (Phase-B scope) |
| Determinations | entomology | ✅ (Phase-B scope) |
| Authentication | — | ✅ Non-goal (API-layer only; DES-001) |

Borderline allocations (decided defaults, movable): Determination → *entomology*;
collecting-event → *entomology* now; media `DEPICTS` — core owns `(:Image)->(:Taxon)`,
entomology owns `(:Image)->(:Specimen)` (the latter schema-only, ETL-unpopulated — no
legacy specimen images).

`entomology` is **one of potentially many extension domains**. All extension entities are
domain-namespaced per cross-cutting principle 7 (`:<Entity>:Entomology`, GraphQL
`EntomologyX`); core entities stay unprefixed. The per-concern sketches below use the bare
label for brevity — read them as the namespaced form.

---

## Concern: Taxonomy · Core ✅ Decided

**Legacy:** `_kingdom … _specie` (FK spine + denormalized optional-rank columns).

**Shape C — hybrid** (chosen over: label-per-rank `A` DISCARDED; single-`:Taxon` `B`
viable-not-chosen; materialized-path `D` DISCARDED as source of truth):

- **Node:** `(:Taxon:<Rank> {...})` — every taxon carries `:Taxon` + exactly one rank
  label.
- **Rank triple-encoded** (full redundancy accepted): the secondary **label** (fast scan/
  traversal anchor), the **`rank` string** (clean API scalar/group/display), the
  **`rankOrdinal` int** (ordering + the parent-above-child rule a label cannot express).
- **Relationship:** `(:Taxon)-[:HAS_PARENT]->(:Taxon)` child→parent (Darwin Core
  `parentNameUsageID`); exactly one parent for an accepted taxon; descendants = reverse
  traversal; reclassification = rewire one edge.
- **Optional ranks are nodes, present only when they exist** (subgenus, subfamily, tribe,
  subspecies, variety, superkingdom, …). No query special-cases them (variable-length
  traversal). "Genus of X" = walk up to the first `:Genus`.
- **Properties:** `taxonId` (ULID), `rank`, `rankOrdinal`, `status` (`accepted|synonym`),
  `scientificName`, `canonicalName`, `nameAuthorship` (verbatim), `nomenclaturalCode`,
  `commonName?`, `published?`, provenance, `legacyKey`/`legacySource`, `legacyExtra?`.
- **Constraints/indexes:** unique `taxonId`; index on `canonicalName`, `legacyKey`, per
  rank-label; integrity rule `parent.rankOrdinal < child.rankOrdinal`; rank = controlled
  enum.
- **Synonym hook:** synonym = `:Taxon {status:"synonym"}` with **no children**, via
  `(:Taxon)-[:SYNONYM_OF]->(:Taxon)` (Species & Nomenclature concern).

### Rank vocabulary (controlled, ordered) — from the legacy schema

| Ord | Rank | Spine | Legacy source |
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
| 170 | species | ● | `_specie.SpeciesCode`/`SpeciesName` |
| 180 | subspecies | | `_specie.Subspecies` |
| 190 | variety | | `_specie.Variety` |

(Ordinals gapped by 10 for future insertion. `_specie._Section` unresolved — DM-Q2.)

---

## Concern: Species & Nomenclature · Core 🟡 Principle set

**Legacy:** `_specie`, `_synonymes`, `_specie.ValidSpCode`.

- Species/subspecies/variety **are `:Taxon` nodes** (ranks 170/180/190); this concern is
  the species-centric data + the accepted/synonym dimension on the taxonomy spine.
- **Authorship distributed to the node it describes** — `SpeciesAuthor`/`SubspAuthor`/
  `VarietyAuthor` land on the `:Species`/`:Subspecies`/`:Variety` node respectively.
- **`nameAuthorship` kept verbatim** (citation fidelity incl. zoological parentheses).
  Optional denormalized `namePublishedYear` / `recombined` on `:Taxon` for cheap reads.
- **DM-Q1 revised & resolved** (supersedes the earlier "`NAME_AUTHORED_BY → :Person` from
  day one"): `nameAuthorship` is *parsed authorship*, not a structured-people source
  (cross-cutting principle 6) — the same kind of free-text string as `_reference.Author`.
  Phase B keeps it **verbatim only**, with **no `:Person` parsing**.
  `(:Taxon)-[:NAME_AUTHORED_BY {seq, year, parenthetical}]->(:Person)` is **schema-defined
  but ETL-deferred** to the post-Phase-B authorship-enrichment pass (year/parenthetical on
  the edge/taxon, never on `:Person`; multi-author = ordered edges). Deferral is
  **lossless** (re-derivable from the retained verbatim string) and **parity-safe**
  (legacy shows `SpeciesAuthor` text, not author pages). Coherent with DM-Q5 — see
  References.
- **Accepted vs synonym:** `status` + `(:Taxon {status:"synonym"})-[:SYNONYM_OF]->
  (:Taxon {status:"accepted"})`; synonyms carry no `:HAS_PARENT` children. Legacy
  `ValidSpCode` + `_synonymes` both collapse into `:SYNONYM_OF`. Legacy PHP
  distribution-propagation across synonyms → query through `:SYNONYM_OF` at read time.
- **Species properties:** `commonName` (single string today — cardinality DM-Q3),
  `published`, `_Section` (DM-Q2). `NumberImages` dropped (derived).
- Distribution, images, references, projects = edges owned by their own concerns.

> **Note — synonym/validity & open species items (direction only; concrete answers
> expected at Phase-B migration implementation — DES-002 is living):**
> - **Validity is derived, not stored.** A taxon is *accepted* ⇔ it has **no outgoing
>   `:SYNONYM_OF`**; *synonym* ⇔ it has one. `status` is a derived read-convenience kept
>   consistent with the edge — the **edge is the single source of truth** (avoids the
>   legacy `ValidSpCode`↔`_synonymes` dual-truth drift). Outgoing-only (a valid taxon may
>   have many *incoming*); no self-loops.
> - **Reconciliation (deferred to implementation):** edge direction/existence from
>   `ValidSpCode`; `:SYNONYM_OF {oldName}` carried **verbatim** from `_synonymes.OldName`
>   (objective vs old-combination — semantics not yet pinned). Invariant: every
>   `:SYNONYM_OF` targets a valid taxon (**no synonym-of-synonym chains**); ETL collapses
>   `A→B→C` ⇒ `A→C` and **F2-04 reports** every collapse/orphan rather than silently
>   fixing. This refines the "both collapse into `:SYNONYM_OF`" bullet above.
> - **DM-Q2 `_Section`:** investigated ⇒ *not* a real rank (free text, sits in the
>   Geo-Info form, absent from the public catalog). Leaning: preserve **verbatim**
>   (`section` / `legacyExtra`), not a `:Rank`; final intent at implementation.
> - **DM-Q3 `commonName`:** legacy is a single Spanish string, no locale/multi — single
>   property is faithful; localized/multiple names = post-migration product, not migration.
> - **No entomology-biology leak in `_specie`** (verified): `TypeLocality` /
>   `TypeDepository` are *generic ICZN nomenclature* → verbatim `:Taxon` props (structured
>   linking deferred); `Distribution` has its own concern; any ad-hoc domain data hides
>   only in `_custominfo` / `jsonData` / `AuxiliaryFields` → `legacyExtra` blob
>   (principle 4), rationalization deferred. **Core stays generic.**

---

## Concern: People / Agents · Core ✅ Decided

**Legacy:** `_personnel` (PK `ShortName`, `_Group` flag overloads it for individuals *and*
teams), `_Authors` (photographers), `_group_personnel` (group→member, `MemberNumber`);
`_Users`/`AuthItem*` **not migrated**.

- **Three distinct node types** (legacy overloading untangled):
  - **`:Person`** — an individual; provenance; exists with/without a login.
  - **`:Group`** — a named team/expedition; `(:Group)-[:HAS_MEMBER {memberNumber}]->
    (:Person)` (faithful from `_group_personnel`).
  - **`:Organization`** — an institution, from `Institution` (affiliation) and
    `TypeDepository`, deduplicated into shared nodes.
- **`:Agent` umbrella label on `:Person` and `:Group` only** (not `:Organization`).
  Data-justified: legacy attribution (`CollectedBy`/`DeterminedBy`/`PreparedBy`) is an FK
  to `_personnel`, which may be an individual *or* a team. GraphQL: `Agent` interface
  implemented by `Person` & `Group`.
- **Role edges:**
  - `(:CollectionEvent)-[:COLLECTED_BY]->(:Agent)`,
    `(:Determination)-[:DETERMINED_BY]->(:Agent)`,
    `(:Specimen)-[:PREPARED_BY]->(:Agent)` — Person **or** Group.
  - `(:Image)-[:PHOTOGRAPHED_BY]->(:Person)` — individuals only (`_Authors`).
  - `(:Person)-[:AFFILIATED_WITH]->(:Organization)`;
    `(:Specimen)-[:DEPOSITED_AT]->(:Organization)` (entomology→core edge).
  - `(:Taxon)-[:NAME_AUTHORED_BY]->(:Person)` — nomenclatural authors. **ETL-deferred
    enrichment, NOT Phase B** (cross-cutting principle 6; DM-Q1/DM-Q5/DM-Q8). The Phase-B
    `:Person`/`:Group` population is *structured* people only (`_personnel` + `_Authors`).
- **No `:User`, no RBAC** (decoupling by deletion). `updatedBy` is a string.
- **`_Authors` folded into `:Person`.**
- **Properties:** `:Person {personId, fullName, name parts, contact, legacyShortName,
  provenance}` · `:Group {groupId, name, legacyShortName}` · `:Organization {orgId, name,
  country, legacyName}`.
- **ETL (Phase B):** split `_personnel` by `_Group`; build `HAS_MEMBER`; resolve
  attribution strings to the right `:Agent`; dedup `Institution`/`TypeDepository` →
  `:Organization` — all DM-Q4. Authorship-string parsing/dedup is **out of Phase B**
  (deferred enrichment — principle 6, DM-Q8).

---

## Concern: Projects & Multi-site scoping · Core ✅ Decided (concept)

**Legacy:** `_projects`, `_project_sp` (Specie ↔ Project M2M).

- `:Project {projectId, name, legacyKey}`; `(:Taxon)-[:IN_PROJECT]->(:Project)` (a taxon
  ∈ one or more).
- **LINBOS** and **Cerambícidos México** become `:Project` nodes; the legacy per-database/
  per-deployment split → a **project-scoped API filter** over one graph; presentation
  (title/logo/URL/watermark) becomes per-project API config.

---

## Concern: Media / Images · Core ✅ Decided (Phase-B scope)

**Legacy:** `_images`. **Verified against both legacy codebases** (`catalog-admin-app`
Yii, `linbos-catalog-frontend` Django/REST) — not assumed.

- **Legacy reality (investigated):** `_images` is a *thin* table — `id`, `_file`
  (filename = md5 + ext, flat dir under `BMS_IMAGES_PATH`), `notes` (caption, free text),
  `SpeciesCode` (**direct FK → species only**), `author_id` (**FK → `_Authors`**,
  nullable). **No** primary/cover flag, sort order, image category (habitus/genitalia/
  label/type), capture date, status, or audit columns. Only the **original** is stored;
  thumb/middle/complete (250/600/1000) are rendered on the fly. Distribution maps and
  project logos are **not** `_images` rows (generated / static assets). `NumberImages` on
  `_specimen`/`_collection`/`_locallity` are dead denormalized counters.
- **S3-compatible object storage** (private bucket, app-mediated; MinIO local dev).
  `:Image {imageId, objectKey, notes, mime, width, height, bytes, checksum, legacyKey}` —
  `objectKey` ← `_file`, `notes` ← caption, `legacyKey` ← `_images.id`;
  `mime/width/height/bytes/checksum` are **derived at ingest** by probing the file (not
  legacy columns; `checksum` powers F2-04 validation). No editorial metadata invented
  (DM-Q9).
- `(:Image)-[:DEPICTS]->(:Taxon)` — the **species** node it is attached to (rank species;
  may be `status:"synonym"`). Legacy surfaces a synonym's photos under the accepted name
  via a ValidSpCode join → in-graph this is **read-time traversal through `:SYNONYM_OF`**
  (same pattern as distribution propagation), not a stored edge.
- `(:Image)-[:DEPICTS]->(:Specimen)` (entomology) — **schema-defined but ETL-unpopulated**:
  legacy has **zero** specimen images (`_specimen.NumberImages` counter notwithstanding).
  Future capability only; Phase B migrates nothing here (same discipline as the DM-Q5
  protologue; principle 6).
- `(:Image)-[:PHOTOGRAPHED_BY]->(:Person)` — from `_Authors {id, name}` (structured
  people → minimal `:Person`; principle 6), **nullable**.
- Bytes served via **REST** (not GraphQL). `NumberImages` dropped (derived).
- **Bytes / storage / serving / renditions / CDN + the legacy filesystem→S3 migration are
  [DES-003](DES-003-media-file-management.md)** (watermarking de-scoped there v2 —
  client-side branding; backend serves clean bytes; legacy stored originals only, so
  migration moves originals + checksum). This concern owns only the `:Image` node + edges.

---

## Concern: References / Bibliography · Core ✅ Decided (Phase-B scope)

**Legacy:** `_reference`, polymorphic `_referencelinks (TableNumber, RecordCode,
ReferenceNo)`. **Verified against both legacy codebases** (`catalog-admin-app` Yii,
`linbos-catalog-frontend` Django/REST) — not assumed.

- **Legacy reality (investigated):** `_reference` is plain descriptive bibliography
  (`Author`, `Editor`, `Title`, `JournalOrEditedBook`, `Volume`, `Pages`, `_Year`,
  `PlacePublished`, `Publisher`, `URL`, `ReferenceType`). **No protologue /
  original-description / nomenclatural-act flag exists anywhere.** `_referencelinks` is
  polymorphic but code implements **only two** `TableNumber` values: `2` →
  `_specie.SpeciesCode` (species bibliography — the only one exposed in the public REST
  API) and `1` → `_specimen.SpecimenCode` (admin-only). No references on
  genus/family/locality/collection/determination. Authorship (`SpeciesAuthor`, free text)
  and synonymy (`_synonymes`, `ValidSpCode`) are **never linked to references** in legacy.
- `:Reference {referenceId, referenceType, title, journalOrEditedBook, volume, pages,
  year, placePublished, publisher, url, authorVerbatim, editorVerbatim, legacyKey}`.
  `authorVerbatim` / `editorVerbatim` are **kept as strings** for citation fidelity,
  mirroring `nameAuthorship` on `:Taxon` (cross-cutting principle 6).
- Polymorphic discriminator **dissolved into two typed edges** (the only two use cases):
  `(:Taxon)-[:CITED_IN]->(:Reference)` (legacy `TableNumber=2`),
  `(:Specimen)-[:CITED_IN]->(:Reference)` (legacy `TableNumber=1`). No `TableNumber`.
- **DM-Q5 resolved.** Legacy references are display-only bibliography with zero structural
  link to authorship or nomenclature, so:
  - **(A)** reference authors are **not** parsed into `:Person` in Phase B —
    `authorVerbatim`/`editorVerbatim` only. `(:Reference)-[:AUTHORED_BY {seq}]->(:Person)`
    and `[:EDITED_BY]` are **schema-defined but ETL-deferred** (enrichment pass, DM-Q8).
  - **(B)** `(:Taxon)-[:NAME_PUBLISHED_IN]->(:Reference)` (Darwin Core `namePublishedIn`,
    the protologue) is **schema-defined but not populated** — legacy has no source data;
    inferring it (e.g. from a year match) would **fabricate nomenclatural claims** in a
    scientific dataset and is rejected. Populated only by future manual curation (DM-Q8).
  - **(C)** combined person-dedup (personnel + photographers + nomenclatural + reference
    authors): **no ETL fuzzy-merge**. Structured people get `:Person` deterministically
    (DM-Q4); parsed authors are enrichment-time only, behind a reviewable candidate-merge
    report. Keeps `app migrate` idempotent (F2-05).

---

## Concern: Collections (collecting events) · Entomology ✅ Decided (Phase-B scope)

**Legacy:** `_collection` (`CollectionCode`, `LocalityCode`, `CollectedBy`, dates, `Site`,
`_Method`, `_Source`, X/Y coords, accuracy, `HostSpcmCode`).

- **`(:CollectionEvent:Entomology) {collectionId, dateCollected, dateCollEnd, dateCollFlag,
  dateCollEndFlag, site, method, source, xCoordinate, yCoordinate, xyAccuracy, legacyKey,
  legacyExtra}`** — principle 7 namespacing.
- `(:CollectionEvent)-[:AT_LOCALITY]->(:Locality:Entomology)` — **un-orphans the Locality
  island** built in v5 (every legacy collection resolves a locality).
- `(:CollectionEvent)-[:COLLECTED_BY]->(:Agent)` — Person|Group via the shared
  **`PersonnelLookup`** (id-first then ShortName fallback; same dual format the legacy
  attribution FKs use, surfaced by the harness during F2-07 implementation).
- `<-[:FROM_COLLECTION]-(:Specimen)` (1→N — verified in legacy).
- `HostSpcmCode` (host/parasite association across `_specimen` rows) **deferred** —
  needs a future host-edge wiring once domain priority emerges; carried in `legacyExtra`.

---

## Concern: Specimens · Entomology ✅ Decided (Phase-B scope)

**Legacy:** `_specimen`, `_dethistory`, `_specimennotes`.

- **`(:Specimen:Entomology) {specimenId, abundance, medium, storage, typeStatus, stageSex,
  datePrepared, datePrepFlag, legacyKey, legacyExtra}`** — principle 7 namespacing.
  `SpeciesCode` and `DeterminedBy/DateDetermined` are **not** stored here; they become the
  most-recent `:Determination` event node (see Determinations).
- `(:Specimen)-[:FROM_COLLECTION]->(:CollectionEvent:Entomology)`.
- `(:Specimen)-[:PREPARED_BY]->(:Agent)` — via `PersonnelLookup`.
- `(:Specimen)-[:DEPOSITED_AT]->(:Organization)` — Organization is the shared core node,
  deduplicated with People-slice institutions via the same normalised
  `org|<lower(trim)>` legacyRef (a "Deposited" value not seen via `_personnel.Institution`
  creates a new `:Organization`).
- `(:Specimen)-[:HAS_NOTE]->(:Note:Entomology)` from `_specimennotes`.
- `(:Specimen)-[:CITED_IN]->(:Reference)` — the deferred `_referencelinks` `TableNumber=1`
  row(s) get wired here (the Specimens slice owns specimen-side citations, per DM-Q5).

---

## Concern: Determinations · Entomology ✅ Decided (Phase-B scope)

**Legacy:** `_specimen.DeterminedBy / DateDetermined / SpeciesCode` (the "current" det per
specimen) **+** `_dethistory` (past dets).

- **`(:Determination:Entomology) {determinationId, date, dateFlag, current, legacyKey,
  legacyExtra}`** — principle 7 namespacing. One *current* node per `_specimen` row
  (legacyRef `det|<SpecimenCode>|current`, `current=true`) **+** one historical node per
  `_dethistory` row (legacyRef `_dethistory|<id>`, `current=false`). Replaces the
  `_specimen.Determined*` columns + the `_dethistory` trail with a single uniform history.
- `(:Specimen)-[:HAS_DETERMINATION]->(:Determination)`,
  `(:Determination)-[:OF_TAXON]->(:Taxon)`,
  `(:Determination)-[:DETERMINED_BY]->(:Agent)` (via `PersonnelLookup`).
- `sequence` is left **derived** (sort by `date` desc at query time + `current=true` is
  the latest) — keeps the ETL simple; DES-002's `{date, sequence}` shape stays compatible.

---

## Concern: Distribution · Core ✅ Decided (Phase-B scope)

A taxon's geographic range — generic biodiversity primitive, decoupled from the legacy
Mexican-state CSV. The v3-direction note is **promoted** at implementation (v5).

**Legacy:** `_specie.Distribution` (CSV; in this catalog all 32 Mexican state
abbreviations + 1 stray junk token kept verbatim — surfaced, not silently dropped).

- **`:Area {areaId, scheme, code, name, legacySource, legacyKey}`** — `scheme` is a
  controlled vocabulary of area systems: `linbos-mx-state` (the verbatim legacy
  abbreviations populated this phase), with `iso-3166-1` / `iso-3166-2` / biogeographic /
  ecoregion / etc. trivially supported by the same shape.
- **`(:Area)-[:WITHIN]->(:Area)`** hierarchy (schema-defined; populated by enrichment when
  crosswalks are curated).
- **`(:Species)-[:OCCURS_IN]->(:Area)`** — bare presence. Richer occurrence semantics
  (establishment means, native/introduced, status) **deferred** — legacy only has presence.
- **DM-Q7 resolved (v5):** Phase B maps `_specie.Distribution` CSV → `:Area
  {scheme:"linbos-mx-state"}` **verbatim** (deduped). **ISO 3166-1 (MX) + ISO 3166-2:MX
  populated in the same slice** as additive curated reference data: each verbatim state
  carries `[:SAME_AS]` to its ISO subdivision (`MX-VER`, `MX-CMX`, …) and every ISO state
  `[:WITHIN]` the country `MX`. Tokens with no ISO equivalent (e.g. the legacy `"M"` junk
  token) stay as verbatim-only — visible as such. Biogeographic / ecoregion / other-country
  schemes remain deferred enrichment; each adds new `:Area` nodes alongside the existing
  ones, never overwrites.
- **Geometry (v5):** Natural Earth 1:10m public-domain (CC0) polygons bundled in repo
  (`crates/app/data/mx-admin{0,1}.geojson`, ~2.4 MB total). Attached at migrate time to
  the ISO `:Area` nodes — properties: `geometryGeojson` (string), `centroid` (Neo4j-native
  `point`), `bbox_{min,max}_{lat,lon}`, `geometrySource`. Verbatim and other-scheme
  `:Area`s reach geometry by single-hop `[:SAME_AS]` traversal — no duplication. NE's
  legacy `MX-DIF` is normalised to modern `MX-CMX` at load; one stray `MX-X01~` junk
  feature is skipped (same don't-fabricate discipline as the legacy `"M"` token).
  Neo4j CE has no native polygon spatial — chosen explicitly: backend serves polygons
  as opaque GeoJSON strings; map rendering / spatial queries are the consuming
  frontend's responsibility (consistent with DES-003 watermark de-scope).
- **Geometry storage format:** `geometryGeojson` is an **RFC 7946 GeoJSON `Feature`**
  (top-level `bbox` per §5, `id`, `properties` carrying `scheme`/`code`/`name`/`source`,
  `geometry`). Chosen for **cross-engine renderability** — drop-in for Leaflet, D3,
  Mapbox GL / MapLibre GL, OpenLayers, deck.gl, Google Maps, QGIS (bare Geometry only
  works in Leaflet & D3; FeatureCollection-of-one is awkward for properties). Coordinates
  WGS84 / EPSG:4326 by GeoJSON spec; Neo4j `point` carries the same CRS implicitly. See
  **DM-Q10** for the format-validation follow-up (we currently trust curated sources).
- Legacy PHP synonym-distribution propagation → read-time traversal through
  `:SYNONYM_OF` (existing pattern; no stored edge).

Core, generic, unprefixed (principle 7).

---

## Concern: Localities · Entomology ✅ Decided (Phase-B scope)

The **collecting place** for specimens — depends on `:CollectionEvent` (entomology), so it
lives in entomology, not core (correction promoted at v5).

**Legacy:** `_locallity` (`LocalityCode` PK + name / lat-long / accuracy / elevation /
country / state / district + alt-coordinate variants).

- **`(:Locality:Entomology) {localityId, name, country, stateProvince, district, latitude,
  longitude, latLongAccuracy, elevation, altCoordinate1..3, legacyKey, legacyExtra}`** —
  **first applied use of cross-cutting principle 7** (Neo4j multi-label generic + domain
  label, mirroring `(:Taxon:<Rank>)` and the `Agent` umbrella).
- **`(:CollectionEvent)-[:AT_LOCALITY]->(:Locality:Entomology)`** — cardinality 1 Locality
  ↔ N CollectionEvents (a place revisited). **AT_LOCALITY edges land with the Collections
  slice** (which owns `:CollectionEvent`).
- Cross-module bridge **`(:Locality:Entomology)-[:WITHIN]->(:Area)`** — one-way
  entomology→core. **Schema-defined but ETL-unpopulated**: legacy doesn't FK Locality→Area
  in any way, and `_locallity.StateProvince` uses full names while
  `_specie.Distribution` uses abbreviations. Curated post-migration (enrichment).
- **Domain-scoped `legacyKey` uniqueness** (principle 7): the unique constraint anchors
  on the namespaced label, not the bare `:Locality` — cross-domain code collisions are
  legitimate as more domains arrive (e.g. an ornithology locality).
- `_locallity.NumberImages` is a dead denormalized counter (verified during the `_images`
  investigation); not projected.

---

## Open Questions (data model)

| # | Question | Concern |
|---|---|---|
| ~~DM-Q1~~ | **Revised & resolved (v3).** Supersedes "`NAME_AUTHORED_BY` from day one": `nameAuthorship` is parsed authorship → **verbatim only in Phase B**; `NAME_AUTHORED_BY {seq,year,parenthetical}` schema-defined but **ETL-deferred** (lossless, parity-safe). Cross-cutting principle 6; enrichment → DM-Q8. | Nomenclature |
| DM-Q2 | `_specie._Section` — real rank, tag/property, or ignore? (domain intent) | Taxonomy/Species |
| DM-Q3 | `commonName` cardinality — single string vs multiple/localized as nodes | Species |
| DM-Q4 | Person/Group/Org disambiguation + dedup (personnel `_Group` split; attribution resolution; `_Authors` fold-in; `Institution`/`TypeDepository`; authorship-string parsing) | ETL/People |
| ~~DM-Q5~~ | **Resolved (v3).** Legacy references = display-only bibliography (species+specimen only; no protologue/authorship link — investigated in both legacy codebases). Verbatim author strings; `AUTHORED_BY`/`EDITED_BY`/`NAME_PUBLISHED_IN` schema-defined but ETL-deferred; no ETL fuzzy-merge. | References/Nomenclature |
| ~~DM-Q6~~ | **Relocated → [DES-003](DES-003-media-file-management.md)** (media watermark/rendition, CDN, bucket layout, presigned TTL) | Media |
| ~~DM-Q7~~ | **Resolved (v5).** Phase B maps `_specie.Distribution` → `:Area {scheme:"linbos-mx-state"}` **verbatim**; ISO 3166-2:MX and other schemes are additive `(:Area)-[:SAME_AS]->(:Area)` crosswalks, deferred enrichment — never a lossy rewrite. | Distribution |
| DM-Q8 | **Authorship-enrichment phase (post-Phase-B):** when nomenclatural/reference authors get nodes, are they `:Person {source}` shared with operational people or a distinct `:Author` label? + the deferred string parse/dedup (reviewable candidate-merge report) + best-effort protologue (`NAME_PUBLISHED_IN`) curation. | Nomenclature/References |
| DM-Q9 | **Image editorial metadata (post-migration, product):** legacy `_images` has no primary/cover flag, gallery order, or image category (habitus/genitalia/label/type), and no specimen images. Add these as *new-system* editorial fields + a specimen-image capability in the admin? Not a migration question — no legacy source. | Media |
| DM-Q10 | **Area geometry format validation (Phase C / API).** Today `geometryGeojson` is curated (Natural Earth) and trusted — no parse-time validation. Once non-curated geometry can enter the system (admin upload, external import, API write), add: (a) RFC 7946 structural validation (`type:"Feature"`, valid Geometry, coords WGS84-bounded); (b) supported-format set (Feature only? accept FeatureCollection-of-one? WKT? KML?) — pick a canonical store form + a small parser surface; (c) reject/repair malformed input; (d) coord-range sanity (lat ∈ [-90,90], lon ∈ [-180,180]) + optional antimeridian flag. | Distribution / API |

## Migration alignment

`app migrate` (disposable CLI subcommand, DES-001) is the forcing function for this
document: each concern is "done" when the ETL loads it and the **validation harness**
passes (record counts, referential integrity, lineage/synonym correctness, media
checksums). The model iterates here as migration reality is discovered; the API is built
only after the model migration is fully validated.

## References

- Darwin Core — `taxonRank`, `parentNameUsageID`, `acceptedNameUsageID`,
  `scientificNameAuthorship`, `namePublishedIn`.
- GBIF Backbone Taxonomy — rank vocabulary & accepted/synonym name-usage model.
- Neo4j data modeling — "labels are access paths, not data"; multi-label nodes.

## Related Documents

- [DES-001 — Foundational Architecture](DES-001-foundational-architecture.md)
- Legacy source repos: `linbos-catalog-frontend`, `catalog-admin-app`, `linbos-cms`
