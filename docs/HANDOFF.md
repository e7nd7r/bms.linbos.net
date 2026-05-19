# Context Handoff — bms.linbos.net

> Purpose: recover full context in a **fresh conversation started inside
> `~/repos/bms.linbos.net`**. This captures the design session that produced the docs in
> `docs/designs/`. Read this, then `docs/designs/DES-001`, `DES-002`, `DES-003`.
> Date of handoff: 2026-05-18.

## 1. What this project is

Greenfield rewrite — a **Biodiversity Management System** for the LINBOS / Cerambícidos
entomological species catalog. It replaces a legacy 3-repo stack, all over one MySQL DB
`catalogo_linbos`:

- `~/repos/linbos-catalog-frontend` — Django 1.8 + AngularJS public catalog + REST API
- `~/repos/catalog-admin-app` — Yii 1.1 / PHP admin CRUD
- `~/repos/linbos-cms` — WordPress ×2 + infra **(out of scope — not migrated)**

Core change: the relational taxonomy/synonym/citation model → a **self-hosted Neo4j
Community Edition** property graph, served by a **Rust** backend, with a **Next.js** admin.

## 2. Repo state (as of handoff)

No code yet. Files present:
- `README.md`, `.gitignore`, `.mcp.json` (trelloui/xray/nvim/ouroflux), `trello-project.toml`
  (board `bms.linbos.net`, id `68eea85fdae5f0255085e1da`)
- `docs/designs/DES-001-foundational-architecture.md` (iter 10)
- `docs/designs/DES-002-graph-data-model.md` (iter 2, **living/authoritative model**)
- `docs/designs/DES-003-media-file-management.md` (iter 1, feature design)
- `docs/adr/` (empty)
- **No git commits yet.** **No Cargo workspace / no Rust code.**

## 3. Locked decisions (do not re-litigate)

- **Graph DB:** self-hosted **Neo4j CE** (Aura too costly; Neon does **not** support Apache
  AGE — only `pg_graphql`, different thing).
- **Backend:** **Rust**. GraphQL-first (**async-graphql**) + targeted **REST**, both on one
  **axum** server. **Admin UI:** TypeScript + React on **Next.js** (separate monorepo app).
- **Architecture:** pragmatic **layered modular monolith** — *not* strict clean arch, **no
  separate `ports/` layer** (trait abstractions live in `domain`). One crate per bounded
  context: `core` (generic) + `entomology` (extension, depends on core; one-way). Per-crate
  folders: `domain/ repositories/ infra/ actions/ api/{graphql,rest}`. `infra` =
  `DatabaseAdapter` (Neo4j) + `CloudProvider` (S3/MinIO); repositories consume infra.
  `app` = thin front door, wires via **axum DI** (`State`/`Extension` + async-graphql
  `.data()`), `serve | migrate` subcommands. **ETL = disposable `app migrate` subcommand.**
- **Cutover:** two-stage **read-replica-first → final big-bang**. Stage 1: idempotent
  one-way MySQL→Neo4j projection into a *staging* graph; legacy stays system-of-record;
  staged writes non-authoritative. Stage 2: single authoritative migrate into fresh prod +
  legacy decommission.
- **Auth:** API-layer only (static Bearer or validated JWT); **no RBAC/users** modeled;
  legacy `_Users`/`AuthItem*` not migrated. Conscious tradeoff (research data, low risk).
- **Data model — Taxonomy ✅:** Shape C — `(:Taxon:<Rank>)` (rank as label **+** `rank`
  string **+** `rankOrdinal`), single `(:Taxon)-[:HAS_PARENT]->(:Taxon)`, optional ranks
  are nodes-when-present. 19-rank vocabulary table in DES-002. Surrogate ULID ids; legacy
  keys kept as indexed `legacyKey`/`legacySource`.
- **Data model — People ✅:** distinct `:Person` / `:Group` (`HAS_MEMBER {memberNumber}`)
  / `:Organization`; `:Agent` umbrella over **Person|Group only** (data-justified by the
  legacy `_personnel._Group` overloading). Roles are edges. `_Authors` folded into
  `:Person`. No `:User`.
- **Data model — Projects ✅ (concept):** `:Project` + `(:Taxon)-[:IN_PROJECT]->`;
  LINBOS/Cerambícidos become projects; site selection = project-scoped API filter (collapses
  the legacy per-database split).
- **Media → S3:** S3-compatible object storage (MinIO local dev); `:Image` holds objectKey
  + metadata. File-management/watermark feature = **DES-003**.
- **Cross-cutting model rules** (DES-002): surrogate identity; three-bucket rule
  (intrinsic→property, entity→edge, count→derived); roles-as-edges; legacy `Custom*`/json
  → `legacyExtra` blob; provenance on every node (`updatedBy` is a string, no `:User`).

## 4. Design docs map

- **DES-001 — Foundational Architecture**: topology, modular monolith, axum/GraphQL/REST,
  cutover, **build roadmap (Phases A–E)**. Data-model sections **superseded** (kept for
  history) → DES-002. Open Questions reduced to resolved arch/people decisions + pointers.
- **DES-002 — Graph Data Model** (LIVING, authoritative): cross-cutting principles, module
  map, per-concern sub-models, rank vocabulary, **open questions DM-Q1–Q7**. Status per
  concern: Taxonomy/People/Projects ✅; Species&Nomenclature 🟡; Media 🟡 (model only,
  bytes→DES-003); References/Collections/Specimens/Localities&Distribution ⬜.
- **DES-003 — Media & File Management** (feature): S3 layout, upload/serving REST,
  per-project watermark **A/B/C (C=hybrid leaning)**, renditions, CDN, presigned TTL,
  legacy filesystem→S3 migration. Has its own open questions.

## 5. Open questions still to resolve (in DES-002 unless noted)

- **DM-Q1** authorship — direction set (keep `nameAuthorship` verbatim **+**
  `(:Taxon)-[:NAME_AUTHORED_BY {seq,year,parenthetical}]->(:Person)` from day one; year &
  parenthetical on edge/taxon not person; multi-author = ordered edges; optional
  denormalized `namePublishedYear`/`recombined`). **Needs final confirm.**
- **DM-Q2** `_specie._Section` — rank, tag/property, or ignore? (domain intent)
- **DM-Q3** `commonName` cardinality — single vs multiple/localized as nodes
- **DM-Q4** person/group/org disambiguation + dedup (ETL)
- **DM-Q5** authorship ↔ References coherence — reference authors as `:Person`
  (`AUTHORED_BY`)? add `(:Taxon)-[:NAME_PUBLISHED_IN]->(:Reference)` (protologue)? combined
  person-dedup. *(This is where the conversation was when it pivoted.)*
- **DM-Q6** → **relocated to DES-003** (media watermark/rendition/CDN/bucket/TTL)
- **DM-Q7** distribution region scheme — ISO 3166-2:MX vs verbatim legacy abbreviations
- **DES-003 Qs**: watermark strategy A/B/C; CDN yes/no; bucket layout & presigned TTL;
  rendition sizes

## 6. Build roadmap (sequential — APPROVED by user)

- **Phase A — Scaffold**: Cargo workspace; `crates/{core,entomology,app}` with intent
  folders; `app` clap `serve|migrate` stubs; `docker-compose.yml` (Neo4j CE + MinIO);
  compiles green; no domain logic.
- **Phase B — Migration ETL + data-model validation**: disposable `app migrate`
  (MySQL→Neo4j + media→S3) concern-by-concern, iterating DES-002; validation harness
  (counts, referential integrity, lineage/synonym, media checksums); idempotent → staging.
- **Phase C — API**: only **after model migration fully validated**; GraphQL+REST per
  crate, merged at front door.
- **Phase D — Admin UI**: Next.js against the API.
- **Phase E — Final cutover**: authoritative migrate → fresh prod; flip; decommission
  legacy.

## 7. Trello — NOT yet created (do this first in the fresh session)

Board `bms.linbos.net` = `68eea85fdae5f0255085e1da` (empty). The `trelloui` MCP is in
`.mcp.json` and **should be available after the restart** that just happened — verify with
`/mcp` or a tool check. The `trelloui` CLI cannot create cards; use the `trelloui` MCP
(`create_card`/`search_cards`) or the `create-card` skill.

**Prepared card set (user-approved):**

| Card | Type | Parent |
|---|---|---|
| `[EPIC-001]` bms.linbos.net — graph migration of the LINBOS/Cerambícidos catalog | epic | — |
| `[DESIGN] DES-001: Foundational Architecture` | docs | EPIC-001 |
| `[DESIGN] DES-002: Graph Data Model` (living; DM-Q1–Q7) | docs | EPIC-001 |
| `[DESIGN] DES-003: Media & File Management` | docs | EPIC-001 |
| `[EPIC001-F1]` Phase A — Scaffold workspace + migrate CLI | feature | EPIC-001 |
| `[EPIC001-F2]` Phase B — Migration ETL + data-model validation | feature | EPIC-001 |
| `[EPIC001-F3]` Phase C — API implementation (blocked by F2) | feature | EPIC-001 |
| `[EPIC001-F4]` Phase D — Admin UI (Next.js) | feature | EPIC-001 |
| `[EPIC001-F5]` Phase E — Final cutover (after F3/F4) | feature | EPIC-001 |

After creating the epic, write its id into DES-001 frontmatter/Related Documents as
`trackId`.

## 8. Working agreement (IMPORTANT — how the user wants this run)

- **No implementation/coding until the plan is approved AND Trello cards exist.** Do not
  auto-start coding even if the user says "let's start." Plan → approve → Trello → build.
- Prefer **conversational iteration**; discuss/whiteboard and **confirm before persisting**
  big changes. The user frequently interrupts large unconfirmed multi-file actions.
- Avoid the multi-select question picker for design clarification — the user prefers prose
  back-and-forth.
- **Pragmatic over dogmatic** (e.g. layered, not strict clean arch; no ports layer).
- **Preserve decision history** — mark superseded/discarded, don't delete.
- Keep DES-002 as the *living* model doc; it iterates throughout Phase B.

## 9. Immediate next steps for the fresh session

1. Confirm the `trelloui` MCP is loaded (post-restart). Create the §7 card set; record the
   epic id as `trackId` in DES-001.
2. Resolve **DM-Q5** (authorship ↔ References coherence) — the conversation paused here —
   then DM-Q1 final confirm, then continue detailing 🟡/⬜ concerns in DES-002 as needed.
3. Only then begin **Phase A scaffold** (per the approved roadmap), tracked under
   `[EPIC001-F1]`.

## 10. Key legacy facts already discovered (don't re-explore)

- Legacy DB `catalogo_linbos`, `_`-prefixed tables, string PKs = taxon names.
- Taxonomy: `_kingdom…_specie` FK spine; optional ranks are denormalized **columns on the
  child main-rank row** (e.g. Subfamily/Tribe on `_genus`, Subspecies/Variety on `_specie`).
- Synonyms: `_specie.ValidSpCode` + `_synonymes`; distribution propagated across synonyms
  in Yii PHP `afterSave`.
- Citations: polymorphic `_referencelinks (TableNumber, RecordCode, ReferenceNo)`
  (TableNumber 2=specie, 1=specimen).
- Collection→Specimen is **1→N** (`_collection` HAS_MANY `_specimen`; verified).
- People overloaded: `_personnel` (`_Group` flag marks group-records), `_group_personnel`
  (group→member, `MemberNumber`), `_Authors` (photographers), `_Users`/`AuthItem*` (auth).
  `CollectedBy`/`DeterminedBy`/`PreparedBy` are FKs to `_personnel` (may be a group).
- Multi-site (LINBOS vs Cerambícidos) is legacy by `MYSQL_DBNAME` env + presentation
  config (`settings.py`), not an in-app filter; `_projects`/`_project_sp` M2M exists.
- Media: legacy filesystem (`BMS_IMAGES_PATH`), on-the-fly PIL watermark, **per-project
  logo** (`linbos_logo` vs `ceramex_logo`), 3 sizes.
