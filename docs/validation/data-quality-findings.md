# Phase-B data-quality findings

Catalog of legacy-data anomalies the F2 ETL validation harness surfaced. **Every
item below is real legacy data, faithfully projected — nothing was fabricated,
nothing silently dropped.** They are documented here so the domain expert who
eventually reviews the migration has one place to look. Most are very small in
count (1–24 rows out of tens of thousands).

**Disposition policy (default):** *keep for now*. These are Stage-1 findings;
Stage-2 cutover is the right moment to decide per-item whether to repair, drop,
or accept. The graph faithfully preserves the legacy state in the meantime.

Cross-references the validation queries in
[`phase-b-entity-checklist.html`](./phase-b-entity-checklist.html).

---

## Findings

### 1. `_personnel` row with empty `ShortName`

| | |
|---|---|
| Source | `_personnel` |
| Count | **1** |
| Symptom | One row in the legacy personnel table has no `ShortName` value. Since `ShortName` is the cross-referencing FK (used by `_collection.CollectedBy`, etc.), a row without it can't participate in attribution. |
| ETL behaviour | Skipped at projection (`tracing::warn!`) — does not become a `:Person` or `:Group`. |
| Surfaced by | `people.rs` (`skipped_no_shortname` counter) |
| Recommended action | Keep for now. Domain expert to inspect the row (likely a stub / data-entry artifact) and either fill in `ShortName` upstream or accept the drop. |

### 2. Synonym `ValidSpCode` pointing to a missing species

| | |
|---|---|
| Source | `_specie.ValidSpCode` |
| Count | **24** |
| Symptom | 24 species marked as synonyms (`SpeciesCode ≠ ValidSpCode`) where the `ValidSpCode` doesn't exist in `_specie`. The pointer is dangling. |
| ETL behaviour | The synonym `:Species` node is still created, but no `:SYNONYM_OF` edge is wired (target doesn't exist). Warned + counted as `dangling`. |
| Surfaced by | `taxonomy.rs` synonym pass (`dangling=24`) |
| Recommended action | Keep for now. Each is a candidate for curation: either the `ValidSpCode` typo is fixable, or the supposed accepted name was deleted upstream. |

### 3. `_referencelinks` (T=2) `RecordCode` pointing to a missing species

| | |
|---|---|
| Source | `_referencelinks WHERE TableNumber=2` |
| Count | **23** rows wired into nothing (out of 1946 T=2 rows, 1920 wired, 3 with NULL keys, 23 dangling species references) |
| Symptom | A species-level citation pointing at a `SpeciesCode` not in `_specie`. |
| ETL behaviour | `(:Species)-[:CITED_IN]->(:Reference)` MERGE silently skips when the species node doesn't exist; counted post-pass as `dangling`. The `:Reference` itself is created normally. |
| Surfaced by | `references.rs` (`dangling=23`) |
| Recommended action | Keep for now. Likely the same species that show up in finding #2 (dangling `ValidSpCode`) — fixing those would also resolve some of these. |

### 4. `_referencelinks` (T=1) row with missing keys

| | |
|---|---|
| Source | `_referencelinks WHERE TableNumber=1` |
| Count | **1** |
| Symptom | The single legacy specimen-citation row has missing `ReferenceNo` or `RecordCode`; the edge cannot be wired. |
| ETL behaviour | Skipped (`cell()` returns `None` → `continue`). |
| Surfaced by | `specimens.rs` (`specimen_citations_wired=0` despite 1 source row) |
| Recommended action | Keep for now. Negligible — 1 row out of 1947 polymorphic-link rows. |

### 5. `_specimen` row with no `CollectionCode`

| | |
|---|---|
| Source | `_specimen` |
| Count | **1** |
| Symptom | A specimen with no parent collection event. |
| ETL behaviour | `:Specimen` node created; `FROM_COLLECTION` edge skipped. |
| Surfaced by | `specimens.rs` (`from_collection_wired=19976` of 19977 specimens) |
| Recommended action | Keep for now. The specimen exists in the catalog but its provenance is incomplete; a curator should decide whether to fill it in or remove it. |

### 6. `_dethistory` rows with `SpeciesCode` not in `_specie`

| | |
|---|---|
| Source | `_dethistory.SpeciesCode` |
| Count | **2** |
| Symptom | Two historical determinations reference a species that doesn't exist in `_specie`. The dethistory rows are otherwise valid. |
| ETL behaviour | `:Determination` node created; `OF_TAXON` edge to the missing species skipped. |
| Surfaced by | `determinations.rs` (`of_taxon_dangling=2`) |
| Recommended action | Keep for now. Likely a renamed/merged species whose old `SpeciesCode` was retained in the dethistory trail. Useful provenance worth preserving. |

### 7. Unused locality — `COLJILI3` / "3 km E Jiliotupa"

| | |
|---|---|
| Source | `_locallity` |
| Count | **1** |
| Symptom | A locality entered in `_locallity` (`Country = "M"`, `StateProvince = "Colima"`) but never referenced by any `_collection` row. |
| ETL behaviour | `:Locality:Entomology` node projected normally; no incoming `AT_LOCALITY` edge. |
| Surfaced by | Validation checklist global "orphan-node sweep" (run during F2-08 review) |
| Recommended action | **Keep for now (explicit decision).** Could be an aborted collecting trip, a planning entry, or a typo on `LocalityCode`. Domain expert to inspect post-cutover via the admin UI. |
| Cross-finding | The `Country = "M"` value here is the **same truncation artifact** that appears in Findings #12 (Organization `country = "M"`) and #15 (Distribution token `"M"`). See the *Systemic `"M"`-truncation pattern* note at the bottom of this document. |

### 8. `_images` rows whose `_file` doesn't exist on disk

| | |
|---|---|
| Source | `_images` × legacy filesystem |
| Count | **19** images across **9** species; **10** of them on **6 species that now have ZERO remaining images** |
| Symptom | 19 image rows reference filenames not present in the 2.0 GB content backup (`linbos-bms-content.backup.tar.gz`). |
| ETL behaviour | `:Image` node created with `bytes=0`, `checksum=""`, `objectKey` still ULID-keyed; no S3 upload attempted. The DB metadata + caption survive even though the bytes don't. |

Species impact:

| Status | Species | `SpeciesCode` | lost | surviving |
|---|---|---|--:|--:|
| **ALL IMAGES LOST** | *Adetus croton* | `adetcrot` | 1 | 0 |
| **ALL IMAGES LOST** | *Estoloides jaliscana* | `estojali` | 1 | 0 |
| **ALL IMAGES LOST** | *Estoloides sinaloana* | `estosina` | 1 | 0 |
| **ALL IMAGES LOST** | *Gigantotrichoderes conicicollis* | `gigaconi` | 2 | 0 |
| **ALL IMAGES LOST** | *Oncideres poecila* | `oncipoec` | 1 | 0 |
| **ALL IMAGES LOST** | *Psyrassa vandevenderi* | `psyrvand` | **4** | 0 |
| partial | *Allotigrinestola sundbergi* | `allosund` | 3 | 1 |
| partial | *Gigantotrichoderes cummingi* | `gigacumm` | 4 | 1 |
| partial | *Monochamus clamator* | `monoclamrubi` | 2 | 4 |

Patterns suggesting two distinct sub-causes:
- **(i) backup-older-than-DB.** The 19 missing files cluster at the **highest legacy image IDs (1466–1728)**, while the 1474 successfully synced files are scattered across the full ID range. Suggests the 1.9 GB content tarball predates the `_images` rows that reference these files — they were added to the DB after the last content backup was taken.
- **(ii) entry-only rows.** 4 of the 19 have filenames with **no extension** (e.g. `11fa6d4af45323e1010d49abc8dbafd0.` — trailing dot, nothing after). These look like records created in the DB where a file was never actually uploaded.

| Surfaced by | `media.rs` (`missing_file_on_disk=19`) + species-impact analysis |
| Recommended action | Keep nodes (metadata is preserved). At Stage-2 cutover: (a) re-pull a fresher content backup and re-run `app migrate media` to attempt to fill in the missing bytes; (b) for any that still don't have a corresponding file, the curator decides per row — delete the `:Image` node or keep as a placeholder with `notes` describing why. The 6 species that lose all images are the most user-visible — flag them for priority in (a). |

### 10. `:Organization` candidate-merges (DM-Q4 outcome)

| | |
|---|---|
| Source | `_personnel.Institution` + `_specimen.Deposited` |
| Count | ~6 clusters across 24 `:Organization` nodes |
| Symptom | The ETL's exact-string normalization (`org\|<lower(trim(Institution))>`) catches case/whitespace only — typos, abbreviations, missing diacritics, and trailing punctuation produce **distinct** nodes for the same physical institution. |
| ETL behaviour | Deterministic only, by design (DM-Q4: "no ETL fuzzy-merge"). Distinct strings → distinct nodes; reviewable merge deferred to post-migration. |
| Surfaced by | Orphan-org sweep + manual review during F2-08 validation |
| Recommended action | Keep for now. Domain expert reviews each cluster at Stage-2 cutover and either confirms a merge (with a one-shot Cypher that moves edges + deletes the absorbed node) or accepts the split as intentional. |

Clear merge candidates (high confidence):

| Cluster | Variants observed | Edges (persons / specimens) | Why distinct in legacy |
|---|---|---|---|
| **Insect Collection, Xavier University, Ohio** | `Insect Collection Xavier University, Ohio` (1) · `Insect Collection, Xavier University, Ohio` (45) · `Insect Collection, Xavier University, Ohio.` (3) | 0 / 49 across 3 nodes | missing comma; trailing period |
| **UNAM Instituto de Biología** | `…, Instituto de Biologia` (1 person) · `…, Instituto de Biología` (15 persons) | 16 / 0 across 2 nodes | missing accent on `ía` |
| **UNAM FES Iztacala** | `…, Facultad de Estudios Superiores Iztacala` (1) · `…, FES Iztacala` (1) | 2 / 0 across 2 nodes | full name vs. abbreviation |
| **Instituto de Biología (orphans)** | `Instituto de Biolog` · `Instituto de Biología` | 0 / 0 (orphan — finding #11 below) | string truncation; likely the same institution as the UNAM Instituto de Biología above, but referenced without the parent UNAM prefix |

Suspicious — needs domain confirmation (don't auto-merge):

| Cluster | Variants | Skew | Hypothesis |
|---|---|---|---|
| **CNIN / CINN** | `CNIN` (7247 specimens) · `CINN` (1) | extreme | typo (CNIN = UNAM's *Colección Nacional de Insectos*) **or** genuinely distinct collection. Curator must decide. |
| **EBCC / EBBC** | `EBCC` (12673) · `EBBC` (5) | extreme | transposition typo **or** distinct collection. Curator must decide. |

Auto-merging "CNIN" and "CINN" at ETL time would silently collapse 13 specimens vs 7000+ onto the wrong target if they're genuinely distinct. The data already reveals the right shape: extreme skew is the signature of a typo; balanced split is more likely a real distinction.

### 11. Orphan `:Organization` nodes (subset of #10)

| | |
|---|---|
| Source | `_personnel.Institution` / `_specimen.Deposited` (truncated strings) |
| Count | **2** |
| Symptom | Two `:Organization` nodes with **zero incoming edges** — `Instituto de Biolog` (truncated) and `Instituto de Biología`. They were created from Institution strings that had no associated person or specimen edges in the projected data. |
| ETL behaviour | Node created (deduped on the truncated string); no edges wired because the source rows that produced them don't survive into the affiliated-person / depositing-specimen graphs. |
| Recommended action | Keep for now. Almost certainly the same as the UNAM Instituto de Biología — should be merged in (or deleted as duplicates of) finding #10's cluster at Stage-2 cutover. |

### 12. `:Organization.country` — gaps and semantic conflation

| | |
|---|---|
| Source | `_personnel.Country` (orgs created via affiliation) + `_specimen.Deposited` (orgs created via depository) |
| Count | **9** orgs with empty `country` (out of 24); **2** orgs with country = `"M"` (truncation/encoding); **2** synonymous spellings of `"México"` / `"Mexico"`. |

Three distinct sub-issues bundled together:

**(a) 7 orgs have no country because they were first seen via `_specimen.Deposited`.**
`specimens.rs::upsert_org` does **not** set `country` — legacy has no Country column on
`_specimen.Deposited`; it's just a free-text institution name. These are typically the
collection codes (`CNIN`, `CINN`, `EBCC`, `EBBC`, `Insect Collection … Xavier …` ×3) — the
3-letter / short-form depositories that are de-facto known to be Mexican institutions
(CNIN, EBCC) but the legacy data doesn't say so explicitly.

**(b) 2 personnel-derived orgs (UA Guerrero, UA Estado de Morelos) inherited an empty
country** — the corresponding `_personnel.Country` was empty. Personnel-derived orgs get
their `country` from the **person's** Country column (see (c) — semantic conflation).

**(c) Semantic conflation — `:Organization.country` is the *person's* country, not the
*organisation's*.** The current ETL (`people.rs::upsert_org`) writes the org's country
from the personnel row's Country field. That's coincidentally correct when the person and
their org share a country (most cases — a Mexican researcher at UNAM), but it would be
misleading for a Mexican researcher at a US institution: we'd record UCB as country
"México". The legacy `_personnel.Country` is the *person's* address country, not the
employer's. Treat the current `org.country` as **best-effort affiliation hint**, not
authoritative org metadata.

**(d) The two `country = "M"` rows** are the same string-truncation pair from finding #11
("Instituto de Biolog…"). Likely "México" → "M" via legacy field truncation in the same row
that truncated the Institution name. Two artifacts, one bug.

**(e) `"México"` (with accent) vs `"Mexico"` (no accent).** Same country-name dedup
problem as the org-name dedup problem — string-level, not value-level identity. Eight orgs
use `México`, one uses `Mexico`.

| ETL behaviour | Faithful per source; conflation is a design artifact, not a bug. |
| Surfaced by | Empty-column inventory on `:Organization` (`country` 37.5% empty) + manual review. |
| Recommended action | Keep for now. At Stage-2 cutover the curator can: (1) populate `country` for the depository-only orgs (CNIN/EBCC etc. → "México"), (2) normalize `"Mexico"` → `"México"`, (3) decide whether `:Organization` deserves its own authoritative country field (ETL-curated, not personnel-derived) or whether person/org country should remain decoupled. The org-country dedup issue dovetails with Finding #10 (org candidate-merges). |

### 13. `:Reference` columns — dead vs type-dependent

| | |
|---|---|
| Source | `_reference` |
| Count | 2 columns dead across all types; 4 columns *look* dead but are correctly sparse by `referenceType` |
| Symptom | The flat empty-column inventory (finding section above) flagged 5 Reference properties at ≥93% empty. Conditional-on-type analysis re-classifies them: most are type-dependent (sparse by design), only two are genuinely dead. |

Conditional empty rates (% empty by `referenceType`):

| Property | books | book-section | journal-article | classification |
|---|--:|--:|--:|---|
| `url` | 100% | 100% | 95% | **dead** — no type populates it. Drop candidate. |
| `legacyExtra` | 100% | 100% | 100% | **dead** — `*Index` helper cols were all empty in legacy. Drop. |
| `editorVerbatim` | 100% | 50% | 99.6% | mostly dead — keep for the 5 book-sections that use it; otherwise drop. |
| `placePublished` | 35% | 20% | 99.4% | **type-dependent** — populated for books/book-sections, irrelevant for journal-articles. |
| `publisher` | 26% | 30% | 99.2% | **type-dependent** — same shape as placePublished. |
| `volume` | 74% | 30% | 1.7% | **type-dependent** — populated for journal-articles, mostly irrelevant for books. |
| `journalOrEditedBook` | 87% | 0% | 0.6% | **type-dependent** — populated for journal-articles + book-sections. |
| `pages` | 7% | 10% | 0.2% | ok across types. |

| ETL behaviour | Faithful per source; sparseness is intrinsic to the heterogeneous citation types. |
| Surfaced by | Conditional analysis during F2-08 validation; supersedes the flat verdicts on these properties in the earlier inventory table. |
| Recommended action | Keep all in place during Phase B. At Stage-2 cutover: drop `url` and `legacyExtra`, retain `editorVerbatim` (rare but high-value when present), leave the type-conditional columns alone. The API/admin UI should render each type's relevant fields and hide irrelevant ones rather than fight the sparseness. |

### 14. Orphan references — 27 uncited bibliography entries

| | |
|---|---|
| Source | `_reference` × `_referencelinks` |
| Count | **27** of 559 references (4.8%) have no incoming `[:CITED_IN]` — 25 journal-articles, 2 books, 0 book-sections. |
| Symptom | Bibliography entries that exist but were never linked to a species via `_referencelinks`. |
| ETL behaviour | `:Reference` node projected normally; no incoming `[:CITED_IN]` because no source row connected it. |
| Surfaced by | Manual check during F2-08 validation. |
| Recommended action | Keep for now. Likely a mix of (a) typed-for-future-use bibliography, (b) refs that *were* linked but to a species that doesn't exist in `_specie` (overlap with finding #3 — 23 dangling species RecordCodes), (c) genuinely orphan / cleanup candidates. Curator can decide post-cutover per item. |

### 16. Duplicate-checksum `:Image` nodes

| | |
|---|---|
| Source | `_images` × content backup (checksum probed at media migrate) |
| Count | **7** duplicate-checksum groups covering **14** images |
| Symptom | Multiple `:Image` rows with byte-identical files (same `checksum`), under distinct `_images.id` values + distinct legacy filenames. Found by the dedup-detection check in the entity-validation checklist. |

Duplicate groups:

| sha256 (prefix) | bytes | legacy IDs | species | kind |
|---|--:|---|---|---|
| `06a370d6897ce195` | 1.11 MB | 1222, 1644 | *Ozodes multituberculatus* | (a) same species |
| `80da0eabb8fa7a9c` | 1.29 MB | 1220, 1642 | *Ozodes multituberculatus* | (a) same species |
| `aa9fac865704b4d6` | 1.30 MB | 1221, 1643 | *Ozodes multituberculatus* | (a) same species |
| `dd427afccc638466` | 270 KB | 1223, 1645 | *Ozodes multituberculatus* | (a) same species |
| `26f2433fcb76265e` | 262 KB | 1406, 1407 | *Aneflomorpha ruficollis* | (a) same species |
| `e9d00db2b7b89038` | 1.01 MB | 805, 809 | *Eburia cruciata* | (a) same species |
| `b5ac76a9d5f801dc` | 604 KB | **1715, 1720** | ***Corynellus lutescens*** + ***Anax amazili*** | **(b) CROSS-SPECIES — needs review** |

Two sub-causes:

**(a) Same-species re-uploads (6 groups, 12 images).** Accidental duplicate uploads — the legacy frontend didn't dedupe on content. Notably *Ozodes multituberculatus*: a batch of 4 images (IDs 1220–1223) was re-uploaded as IDs 1642–1645 with identical content but new md5+ext filenames. The species shows 8 images in the catalog but really has only 4 unique. Pure storage waste — no semantic harm.

**(b) Cross-species duplicate (1 group, 2 images, IDs 1715 + 1720).** The **same image is attributed to two different species** — *Corynellus lutescens* and *Anax amazili*. Three possible interpretations:
- one record has a wrong-species attribution (data-entry mistake);
- a placeholder / generic image was reused for two unrelated species;
- the two species are synonyms (or closely related) and share a legitimate type / habitus photo.

Of the 7 dup groups, **only this one warrants a curator's eye** — the rest are storage hygiene.

| ETL behaviour | Both copies projected as separate `:Image` nodes with their own `imageId` ULIDs and S3 keys. Faithful — the duplication is real legacy state. |
| Surfaced by | "Duplicate checksum" check in [`phase-b-entity-checklist.html`](./phase-b-entity-checklist.html) (`:Image` section). |
| Recommended action | Keep for now. At Stage-2 cutover the curator: (a) confirms the same-species re-uploads can be collapsed (re-point the `DEPICTS` edge of each later duplicate to the earlier `:Image`, delete the dupe + its S3 object); (b) investigates the cross-species pair and corrects whichever attribution is wrong (or splits if the photo is genuinely shared / a placeholder). |
| Limitation worth noting | Only **byte-identical** duplicates are caught. Visual-but-not-byte duplicates (resized, re-compressed, slight crop) escape sha256 detection and would need perceptual-hash comparison (pHash, dHash) — a separate enrichment if image dedup ever becomes a priority. |

### 17. `:Locality:Entomology` empty `altCoordinate1/2/3` columns

| | |
|---|---|
| Source | `_locallity` |
| Count | **3** columns × 81 rows = **243** empty cells (100% empty across all localities) |
| Symptom | `_locallity.AltCoordinate1`, `AltCoordinate2`, `AltCoordinate3` are columns that exist in legacy schema but are **never populated** in any of the 81 locality rows. |
| ETL behaviour | Faithful — empty values projected as empty `:Locality:Entomology` properties. |
| Surfaced by | Empty-column inventory on `:Locality:Entomology`. |
| Recommended action | **DROP at Stage-2 cutover.** Three dormant columns provisioned in legacy but never used; no data to lose. Other low-incidence locality cols (`latLongAccuracy` 8.6%, `legacyExtra` 8.6%, `elevation` 2.5%) are populated where it matters — keep those. |

### 15. Distribution token `"M"` with no ISO equivalent

| | |
|---|---|
| Source | `_specie.Distribution` CSV |
| Count | **1** distinct token; appears on **4** species rows; **0** species use it alone (every affected species has other legitimate state codes too) |
| Symptom | A single-letter `"M"` token at the **trailing end** of 4 species' Distribution CSVs. |

Affected rows (verbatim from `_specie.Distribution`):

| `SpeciesCode` | `scientificName` | `_specie.Distribution` |
|---|---|---|
| `acrolong` | *Acrocinus longimanus* | `Chis., Hgo., Jal., M` |
| `coloramo` | *Colobothea ramosa* | `Chis., M` |
| `pseusuba` | *Pseudoperiboeum subarmatum* | `Chis., D.F., Gro., Jal., M` |
| `triaseri` | *Triacetelus sericatus* | `Gro., Jal., M` |

| Most plausible cause | A **truncated `"Méx."`** (Estado de México). All 4 instances are the last token, and all 4 share the same trailing-letter pattern — suggests a systemic transcription/encoding artifact, not 4 independent accidents. Could be a UTF-8/Latin1 mishap or a copy-paste that lost the `éx.` chars during legacy data entry. |
| ETL behaviour | Faithful: created `:Area {scheme:"linbos-mx-state", code:"M"}`; 4 `OCCURS_IN` edges wired to it; no `[:SAME_AS]` crosswalk (no ISO mapping for `"M"`). The token is visible exactly as legacy stored it. |
| Surfaced by | `distribution.rs` (`unmapped_verbatim=1`) + manual review. |
| Recommended action | Keep for now. **Curator decision at Stage-2**: confirm intent (`"M"` → `"Méx."`?) and either:<br>(a) normalize at source (`UPDATE _specie SET Distribution = REPLACE(...)` then re-migrate), or<br>(b) post-migration Cypher one-shot: rewire the 4 `OCCURS_IN` edges from `:Area{code:"M"}` to `:Area{code:"Méx."}` and delete the `"M"` node.<br>Either way, none of the 4 species *loses* distribution data — they all already occur in `"Méx."` co-implicitly via the truncation, or simply gain coverage if `"M"` was meant as something else. |

---

## Conventions in this catalog

- **"Keep for now"** means: the legacy data is preserved verbatim in the graph; no
  silent repair or drop. The harness surfaced the anomaly; the doc records it.
- Findings here are *expected* (not bugs in the ETL). Bugs would mean the harness
  *missed* something, not that it found something. Each item is corroborated by a
  direct source query against `linbos-mysql`.
- These are Stage-1 (disposable ETL) findings. Stage-2 cutover should revisit
  each item and either: (a) accept, (b) fix upstream in the source then re-migrate,
  (c) record a deliberate transformation policy.

## Empty-column inventory (per entity)

Swept via the validation queries in
[`phase-b-entity-checklist.html`](./phase-b-entity-checklist.html), run against
the live staging graph after F2-08. Each column's "empty" count is `NULL` ∪
`""`. Verdicts: **DROP candidate** (≥95% empty + low signal), **fold→legacyExtra**
(70–95% empty, keep as JSON blob), **review** (40–70%, decide per case), **ok**
(<40% or required).

### `:Taxon` (3,970 nodes)

| Property | empty | % | verdict |
|---|--:|--:|---|
| `commonName` | 3970 | **100.0%** | **DROP** — `_specie.CommonName` provisioned but **never populated** in legacy (0 of 2877 species). |
| `legacyExtra` | 2735 | 68.9% | review — non-species ranks have no Custom* cols. Species fill ~57%. |
| `nameAuthorship` | 1320 | 33.2% | ok — only species/subsp/var carry authorship; non-species ranks empty by design. |
| `published` | 0 | 0.0% | ok — always set (0/1 for species, -1 sentinel for non-species). |

### `:Person` (61 nodes)

| Property | empty | % | verdict |
|---|--:|--:|---|
| `title` | 61 | **100.0%** | **DROP** — `_personnel.Title` never populated. |
| `phone` | 50 | 82.0% | fold→legacyExtra — sparse contact info. |
| `email` | 47 | 77.0% | fold→legacyExtra — sparse contact info. |
| `address`, `country` | 29 ea. | 47.5% | review — about half the personnel have addresses. |
| `firstName`, `lastName` | 19 ea. | 31.1% | ok — folded-in `_Authors` persons only have `fullName`. |
| `legacyExtra` | 18 | 29.5% | ok |

### `:Group` (74 nodes) · `:Organization` (24) · `:Project` (2)

| Entity | Property | empty | % | verdict |
|---|---|--:|--:|---|
| Group | `name`, `legacyShortName` | 0 | 0% | ok |
| Group | `legacyExtra` | 1 | 1.4% | ok |
| Organization | `name` | 0 | 0% | ok |
| Organization | `country` | 9 | 37.5% | review |
| Project | `name`, `alias` | 0 | 0% | ok |

### `:Reference` (559 nodes)

| Property | empty | % | verdict |
|---|--:|--:|---|
| `legacyExtra` | 559 | **100.0%** | **DROP** — `AuthorIndex`/`TitleIndex`/`JournalOrEditedBookIndex` were all empty in legacy. |
| `editorVerbatim` | 552 | **98.7%** | **DROP** — only 7 references have an editor (book-section type). |
| `url` | 533 | **95.3%** | **DROP** — `_reference.URL` essentially never populated. |
| `placePublished` | 528 | 94.5% | fold→legacyExtra |
| `publisher` | 525 | 93.9% | fold→legacyExtra |
| `volume` | 35 | 6.3% | ok |
| `journalOrEditedBook` | 30 | 5.4% | ok |
| `pages` | 4 | 0.7% | ok |
| `title`, `year`, `authorVerbatim`, `family` | 0 | 0% | ok |

### `:Area` (66 nodes — 33 verbatim + 32 ISO subdivs + 1 ISO country)

| Property | empty | % | verdict |
|---|--:|--:|---|
| `geometryGeojson` | 33 | 50.0% | ok — by design, verbatim `linbos-mx-state` nodes have no geometry; ISO ones do. |
| `centroid` | 33 | 50.0% | ok — same split. |
| `scheme`, `code`, `name` | 0 | 0% | ok |

### `:Image` (1,493 nodes)

| Property | empty | % | verdict |
|---|--:|--:|---|
| `notes` | 664 | 44.5% | review — 56% of images have a caption. |
| `checksum` | 19 | 1.3% | ok — matches the 19 missing-on-disk files (finding #8). |
| `mime`, `legacyFilename` | 0 | 0% | ok |

### `:Locality:Entomology` (81 nodes)

| Property | empty | % | verdict |
|---|--:|--:|---|
| `altCoordinate1`, `altCoordinate2`, `altCoordinate3` | 81 ea. | **100.0%** | **DROP** — `_locallity.AltCoordinate*` never populated. |
| `latLongAccuracy` | 7 | 8.6% | ok |
| `legacyExtra` | 7 | 8.6% | ok |
| `elevation` | 2 | 2.5% | ok |
| `country`, `stateProvince`, `district`, `latitude`, `longitude` | 0 | 0% | ok |

### `:CollectionEvent:Entomology` (7,152 nodes)

| Property | empty | % | verdict |
|---|--:|--:|---|
| `dateCollEndFlag` | 7152 | **100.0%** | **DROP** — flag column never populated. |
| `xyAccuracy` | 7152 | **100.0%** | **DROP** — `_collection.XYAccuracy` never populated. |
| `source` | 5486 | 76.7% | fold→legacyExtra |
| `site` | 1424 | 19.9% | ok |
| `method`, `xCoordinate`, `yCoordinate`, `legacyExtra` | 83–88 | ~1.2% | ok |
| `dateCollected`, `dateCollEnd`, `dateCollFlag` | 0 | 0% | ok |

### `:Specimen:Entomology` (19,977 nodes)

| Property | empty | % | verdict |
|---|--:|--:|---|
| `storage` | 19977 | **100.0%** | **DROP** — `_specimen.Storage` never populated. |
| `typeStatus` | 19975 | **99.99%** | **KEEP but flag** — only 2 type specimens recorded; small but nomenclaturally critical. |
| `stageSex` | 13205 | 66.1% | review — ~34% of specimens have stage/sex data. |
| `medium`, `abundance` | 70–125 | <1% | ok |
| `datePrepared`, `datePrepFlag`, `legacyExtra` | 0 | 0% | ok |

### `:Determination:Entomology` (20,103 nodes)

| Property | empty | % | verdict |
|---|--:|--:|---|
| `legacyExtra` | 20103 | **100.0%** | **DROP** — no Custom* cols projected for determinations. |
| `dateFlag` | 126 | 0.6% | ok — only `_dethistory` rows set the flag. |
| `date`, `current` | 0 | 0% | ok |

### `:Note:Entomology` (56 nodes)

| Property | empty | % | verdict |
|---|--:|--:|---|
| `text` | 4 | 7.1% | review — a few notes are blank text. |
| `date`, `by` | 0 | 0% | ok |

---

### Summary — drop candidates (≥95% empty)

| Entity | Property | % empty |
|---|---|--:|
| Taxon | `commonName` | 100% |
| Person | `title` | 100% |
| Reference | `legacyExtra` | 100% |
| Reference | `editorVerbatim` | 98.7% |
| Reference | `url` | 95.3% |
| Locality | `altCoordinate1`/`2`/`3` | 100% × 3 |
| CollectionEvent | `dateCollEndFlag` | 100% |
| CollectionEvent | `xyAccuracy` | 100% |
| Specimen | `storage` | 100% |
| Determination | `legacyExtra` | 100% |

**12 properties** are strong drop candidates — entirely or near-entirely unused in legacy. None of them carries information; removing them at Stage-2 cutover would simplify the API surface and the admin UI without losing anything. Specimen `typeStatus` is the one exception: 19,975 of 19,977 empty, but the **2 that are set are nomenclaturally important** (type specimens) — keep.

**Recommendation**: leave them in place during Phase B (faithful projection); record decisions per row at Stage-2 cutover. Use the verdicts above as the worksheet.

---

## Systemic patterns spanning multiple findings

A few legacy artifacts manifest the *same* underlying issue across multiple tables.
Worth highlighting because fixing the root cause repairs several findings at once.

### Pattern A: `"M"` truncation of `"México"`

The string `"M"` appears as a single-character value in **three different legacy tables**,
in places that should hold the full `"México"`:

| Where | Finding | Cells affected |
|---|---|---|
| `_specie.Distribution` CSV tokens | #15 | 4 species (4 OCCURS_IN edges to `:Area{code:"M"}`) |
| `_personnel.Country` / specimen-derived org country | #12 sub-(d) | 2 `:Organization` nodes |
| `_locallity.Country` | #7 | 1 `:Locality:Entomology` node |

All instances share the same single-letter shape, all sit in fields that elsewhere
contain `"México"` (with accent), and all three sources are clearly intended to mean the
country. Most likely root cause: a transcription / encoding pass somewhere upstream
(legacy import script, CSV paste, or Latin1↔UTF-8 round-trip mishap) truncated `"Méx."`
or `"México"` to just the first character.

**Recommended action**: at Stage-2 cutover, a single curator-confirmed normalization
(`UPDATE … SET country = 'México' WHERE country = 'M'`, applied at-source on
`_personnel`, `_locallity`, and the matching distribution token, then re-migrate) repairs
all three findings in one motion. Don't normalize at ETL time — it could mask a different
root cause if `"M"` ever genuinely meant something other than `"México"`.

### Pattern B: case / whitespace / punctuation drift in free-text identity strings

Same shape across multiple entities — distinct legacy strings refer to the same real-world
entity, defeating exact-string dedup:

| Where | Finding | Examples |
|---|---|---|
| `:Organization.name` | #10 | "Insect Collection Xavier University, Ohio" (×3 spellings); UNAM Instituto de Biolog{ía,ia} |
| `:Organization.country` | #12 sub-(e) | `"México"` (8 orgs) vs `"Mexico"` (1) |

Both share the same DM-Q4 solution: deferred reviewable merge with curator confirmation
(no auto-fuzzy-merge at ETL).

### Pattern C: legacy columns provisioned but never populated

13 columns at ≥95% empty across various entities (full list in *Drop candidates* table
above). All are candidates to drop at Stage-2; none carries usable information today.

---

## Status snapshot

10-concern Phase-B pipeline counts as of F2-08:

| Subgraph | Nodes | Notes |
|---|--:|---|
| Taxon | 3,970 | 3,781 main + 189 optional ranks |
| Person + Group + Organization | 152 | (61 + 74 + 17) |
| Project | 2 | |
| Reference | 559 | |
| Area | 66 | 33 verbatim + 32 ISO subdivs + 1 ISO country |
| Locality | 81 | 1 unused (finding #7) |
| CollectionEvent | 7,152 | |
| Specimen | 19,977 | 1 missing CollectionCode (finding #5) |
| Determination | 20,103 | 19,977 current + 126 historical |
| Note | 56 | |
| Image | 1,493 | 19 missing on disk (finding #8) |

Total: ~53,600 nodes across the staging graph.
