---
title: "DES-002: Graph Data Model"
date: 2026-05-18
status: draft
iteration: 2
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
| Media / Images | core | 🟡 |
| References / Bibliography | core | ⬜ |
| Localities & Distribution | core | ⬜ |
| Collections / collecting events | entomology | ⬜ |
| Specimens | entomology | ⬜ |
| Determinations | entomology | ⬜ |
| Authentication | — | ✅ Non-goal (API-layer only; DES-001) |

Borderline allocations (decided defaults, movable): Determination → *entomology*;
collecting-event → *entomology* now; media `DEPICTS` — core owns `(:Image)->(:Taxon)`,
entomology owns `(:Image)->(:Specimen)`.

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
  **Direction (DM-Q1, pending confirm):** also add `(:Taxon)-[:NAME_AUTHORED_BY
  {seq, year, parenthetical}]->(:Person)` **from day one**; year + parenthetical
  (recombination) live on the **edge/taxon**, never on the `:Person`; multi-author =
  ordered edges; optional denormalized `namePublishedYear` / `recombined` on `:Taxon` for
  cheap reads. Nomenclatural authors are a **distinct `:Person` population** (historical/
  dead; parsed from authorship strings; rarely in `_personnel`). **Coherence to resolve
  with the References concern** — see DM-Q5.
- **Accepted vs synonym:** `status` + `(:Taxon {status:"synonym"})-[:SYNONYM_OF]->
  (:Taxon {status:"accepted"})`; synonyms carry no `:HAS_PARENT` children. Legacy
  `ValidSpCode` + `_synonymes` both collapse into `:SYNONYM_OF`. Legacy PHP
  distribution-propagation across synonyms → query through `:SYNONYM_OF` at read time.
- **Species properties:** `commonName` (single string today — cardinality DM-Q3),
  `published`, `_Section` (DM-Q2). `NumberImages` dropped (derived).
- Distribution, images, references, projects = edges owned by their own concerns.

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
  - `(:Taxon)-[:NAME_AUTHORED_BY]->(:Person)` — nomenclatural authors (see Nomenclature).
- **No `:User`, no RBAC** (decoupling by deletion). `updatedBy` is a string.
- **`_Authors` folded into `:Person`.**
- **Properties:** `:Person {personId, fullName, name parts, contact, legacyShortName,
  provenance}` · `:Group {groupId, name, legacyShortName}` · `:Organization {orgId, name,
  country, legacyName}`.
- **ETL:** split `_personnel` by `_Group`; build `HAS_MEMBER`; resolve attribution strings
  to the right `:Agent`; dedup `Institution`/`TypeDepository` → `:Organization`;
  authorship-string author parsing/dedup — all DM-Q4.

---

## Concern: Projects & Multi-site scoping · Core ✅ Decided (concept)

**Legacy:** `_projects`, `_project_sp` (Specie ↔ Project M2M).

- `:Project {projectId, name, legacyKey}`; `(:Taxon)-[:IN_PROJECT]->(:Project)` (a taxon
  ∈ one or more).
- **LINBOS** and **Cerambícidos México** become `:Project` nodes; the legacy per-database/
  per-deployment split → a **project-scoped API filter** over one graph; presentation
  (title/logo/URL/watermark) becomes per-project API config.

---

## Concern: Media / Images · Core 🟡 Principle set

**Legacy:** `_images`; filesystem storage + on-the-fly PIL watermark; **per-project logo**.

- **S3-compatible object storage** (private bucket, app-mediated; MinIO local dev).
  `:Image {imageId, objectKey, mime, width, height, bytes, checksum, notes, legacyKey}`.
- `(:Image)-[:DEPICTS]->(:Taxon)` (core) / `->(:Specimen)` (entomology);
  `(:Image)-[:PHOTOGRAPHED_BY]->(:Person)`.
- Bytes served via **REST** (not GraphQL). `NumberImages` dropped (derived).
- **Object storage, upload/serving, per-project watermarking, renditions, CDN, and the
  legacy filesystem→S3 migration are a separate feature design:
  [DES-003 — Media & File Management](DES-003-media-file-management.md).** This concern
  owns only the `:Image` node + its edges.

---

## Concern: References / Bibliography · Core ⬜ Scoped

**Legacy:** `_reference`, polymorphic `_referencelinks (TableNumber, RecordCode,
ReferenceNo)`.

- `:Reference {referenceId, referenceType, title, journalOrEditedBook, volume, pages,
  year, placePublished, publisher, url, legacyKey}` (legacy `author`/`editor` strings —
  see coherence below).
- Polymorphic discriminator **dissolved into typed edges**:
  `(:Taxon)-[:CITED_IN]->(:Reference)` (legacy `TableNumber=2`),
  `(:Specimen)-[:CITED_IN]->(:Reference)` (legacy `TableNumber=1`). No `TableNumber`.
- **Authorship coherence (DM-Q5) — open.** `_reference.author` is a string, *and*
  nomenclatural authorship (Nomenclature concern) introduces `:Person` authors. These
  overlap heavily (the author of a name usually authored the publication establishing it).
  To resolve while iterating:
  - whether reference authors also become `(:Reference)-[:AUTHORED_BY {seq}]->(:Person)`
    (consistency, shared `:Person` population);
  - whether to add `(:Taxon)-[:NAME_PUBLISHED_IN]->(:Reference)` (Darwin Core
    `namePublishedIn` — the protologue) — legacy does not explicitly capture the
    original-description reference, so best-effort/optional;
  - the combined person-dedup blast radius (personnel + photographers + nomenclatural
    authors + reference authors) — accept duplicates initially, flag for manual merge.

---

## Concern: Collections (collecting events) · Entomology ⬜ Scoped

**Legacy:** `_collection` (`CollectionCode`, `LocalityCode`, `CollectedBy`, dates, `Site`,
`_Method`, `_Source`, X/Y coords, accuracy, `HostSpcmCode`).

- `:CollectionEvent {collectionId, dateCollected, dateCollEnd, site, method, source,
  xCoordinate, yCoordinate, xyAccuracy, legacyKey}`.
- `-[:AT_LOCALITY]->(:Locality)`, `-[:COLLECTED_BY]->(:Agent)`,
  `<-[:FROM_COLLECTION]-(:Specimen)` (1→N — verified in legacy). `HostSpcmCode` (host/
  parasite association) — detail pending.

---

## Concern: Specimens · Entomology ⬜ Scoped

**Legacy:** `_specimen`, `_dethistory`, `_specimennotes`.

- `:Specimen {specimenId, abundance, medium, storage, typeStatus, stageSex, dates,
  legacyKey}`.
- `-[:FROM_COLLECTION]->(:CollectionEvent)`, `-[:PREPARED_BY]->(:Agent)`,
  `-[:DEPOSITED_AT]->(:Organization)`, `-[:HAS_DETERMINATION]->(:Determination)`,
  `-[:HAS_NOTE]->(:Note)`.
- **`:Determination` event node** `{date, sequence}` `-[:DETERMINED_BY]->(:Agent)`,
  `-[:OF_TAXON]->(:Taxon)` — replaces `_specimen.DeterminedBy/DateDetermined` + the
  `_dethistory` trail with one uniform determination history.

---

## Concern: Localities & Distribution · Core ⬜ Scoped

**Legacy:** `_locallity`; `_specie.Distribution` (CSV of Mexican state abbrevs).

- `:Locality {localityId, name, country, stateProvince, district, latitude, longitude,
  latLongAccuracy, elevation, legacyKey}` ← `_collection -[:AT_LOCALITY]->`.
- **Distribution → edges, not CSV:** `(:Taxon)-[:OCCURS_IN]->(:Region)`, controlled
  `:Region` set. **Open (DM-Q7):** ISO 3166-2:MX vs verbatim legacy abbreviations. Legacy
  PHP synonym-distribution propagation → read-time traversal through `:SYNONYM_OF`.

---

## Open Questions (data model)

| # | Question | Concern |
|---|---|---|
| DM-Q1 | `nameAuthorship` verbatim + `NAME_AUTHORED_BY` from day one — confirm edge-props (`seq/year/parenthetical`), multi-author = ordered edges, optional denormalized `namePublishedYear`/`recombined` | Nomenclature |
| DM-Q2 | `_specie._Section` — real rank, tag/property, or ignore? (domain intent) | Taxonomy/Species |
| DM-Q3 | `commonName` cardinality — single string vs multiple/localized as nodes | Species |
| DM-Q4 | Person/Group/Org disambiguation + dedup (personnel `_Group` split; attribution resolution; `_Authors` fold-in; `Institution`/`TypeDepository`; authorship-string parsing) | ETL/People |
| DM-Q5 | Authorship ↔ References coherence — reference authors as `:Person` (`AUTHORED_BY`)? add `NAME_PUBLISHED_IN` (protologue)? combined person-dedup strategy | References/Nomenclature |
| ~~DM-Q6~~ | **Relocated → [DES-003](DES-003-media-file-management.md)** (media watermark/rendition, CDN, bucket layout, presigned TTL) | Media |
| DM-Q7 | Distribution region scheme — ISO 3166-2:MX vs verbatim legacy abbreviations | Distribution |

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
