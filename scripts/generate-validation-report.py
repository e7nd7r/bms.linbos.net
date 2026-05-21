#!/usr/bin/env python3
"""Generate the BMS data-quality validation report.

Re-runnable. Queries the live Neo4j catalog (``bms-neo4j`` container) and
emits a self-contained, single-file HTML report at
``docs/validation/data-quality-report.html``.

The report targets non-technical curators (UNAM entomology team). It
deliberately avoids software-engineering jargon — no Cypher, no
"node/edge/schema/ETL/harness". The body talks about *species*,
*specimens*, *localities*, *people* and *organisations*.

Visually it borrows the Ouroflux brand (dark theme, lapis / fandango
gradient, Inter type) and accents it with the Linbos / Cerambícidos
identity (institutional green + UNAM Instituto de Biología credit in the
footer) to signal whose dataset is on display.

Usage::

    python3 scripts/generate-validation-report.py
"""

from __future__ import annotations

import base64
import csv
import io
import os
import subprocess
import sys
from dataclasses import dataclass, field
from datetime import datetime, timezone
from html import escape
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ENV_FILE = ROOT / ".env"
OUT_FILE = ROOT / "docs" / "validation" / "data-quality-report.html"
ASSETS_DIR = ROOT / "docs" / "validation" / "assets"
OUROFLUX_LOGO_PATH = ASSETS_DIR / "ouroflux-logo.svg"
LINBOS_LOGO_PATH = ASSETS_DIR / "linbos-logo.png"
CONTAINER = "bms-neo4j"


def data_uri(path: Path, mime: str) -> str:
    """Return a `data:<mime>;base64,...` URI for `path`.

    Used to inline brand logos so the report HTML is fully self-contained
    and can be shared without dragging an `assets/` directory along.
    """
    raw = path.read_bytes()
    b64 = base64.b64encode(raw).decode("ascii")
    return f"data:{mime};base64,{b64}"


OUROFLUX_LOGO_SRC = data_uri(OUROFLUX_LOGO_PATH, "image/svg+xml")
LINBOS_LOGO_SRC = data_uri(LINBOS_LOGO_PATH, "image/png")


# ---------------------------------------------------------------------------
# Neo4j plumbing
# ---------------------------------------------------------------------------

def env_password() -> str:
    if not ENV_FILE.exists():
        sys.exit(f"missing {ENV_FILE} — copy .env.example first")
    for line in ENV_FILE.read_text().splitlines():
        if line.startswith("NEO4J_PASSWORD="):
            return line.split("=", 1)[1].strip()
    sys.exit("NEO4J_PASSWORD not set in .env")


PASSWORD = env_password()


def cy(query: str) -> list[dict[str, str]]:
    """Run a Cypher query and return rows as dicts (column → string value)."""
    cmd = [
        "docker", "exec", CONTAINER,
        "cypher-shell", "-u", "neo4j", "-p", PASSWORD,
        "--format", "plain", query,
    ]
    proc = subprocess.run(cmd, capture_output=True, text=True)
    if proc.returncode != 0:
        sys.stderr.write(f"\n[cypher-shell error]\nquery: {query}\nstderr: {proc.stderr}\n")
        proc.check_returncode()
    reader = csv.DictReader(io.StringIO(proc.stdout))
    rows = []
    for row in reader:
        rows.append({
            (k.strip() if isinstance(k, str) else k): (v.strip() if isinstance(v, str) else v)
            for k, v in row.items()
        })
    return rows


def scalar(query: str, column: str) -> str:
    rows = cy(query)
    if not rows:
        return "0"
    return rows[0].get(column, "0") or "0"


# ---------------------------------------------------------------------------
# Findings — written in plain language for a non-technical audience.
# ---------------------------------------------------------------------------

# Severity → (palette colour, human label, sort weight).
SEVERITY_META = {
    "action": ("#E39CCB", "Action needed", 1),
    "heads":  ("#B53389", "Heads up",      2),
    "info":   ("#7CADDF", "Informational", 3),
    "good":   ("#229393", "Looks good",    4),
}


@dataclass
class Finding:
    id: int
    title: str
    severity: str   # action | heads | info | good
    category: str   # e.g. "People", "Localities"
    summary: str    # one-line headline (HTML allowed)
    detail: str     # one or two short paragraphs (HTML allowed)
    action: str     # recommended next step, in plain language
    metric_query: str = ""        # if set, headline number for the card
    metric_column: str = "n"
    metric_label: str = "records"
    table_query: str = ""         # optional sample table
    table_columns: list[str] = field(default_factory=list)
    table_headers: list[str] = field(default_factory=list)  # display headers
    crosslinks: list[int] = field(default_factory=list)


FINDINGS: list[Finding] = [
    Finding(
        id=1,
        title="One person record is completely empty",
        severity="heads",
        category="People",
        summary="A single record in the People section has no name, no email, no country — every field is blank.",
        detail=(
            "It came from the bibliography author list (legacy author #7) but never had any "
            "information filled in. Probably a placeholder that was never completed. "
            "It currently shows up as a nameless entry in the people directory."
        ),
        metric_query="MATCH (p:Person) WHERE p.fullName IS NULL OR p.fullName = '' RETURN count(p) AS n;",
        metric_label="person record",
        table_query=(
            "MATCH (p:Person) WHERE p.fullName IS NULL OR p.fullName = ''\n"
            "RETURN p.legacyRef AS legacy_reference, p.legacyKey AS legacy_key;"
        ),
        table_columns=["legacy_reference", "legacy_key"],
        table_headers=["Legacy reference", "Legacy key"],
        action="Either fill in the missing name fields or remove the record if it's not needed.",
    ),
    Finding(
        id=2,
        title="24 synonym entries point at a species that doesn't exist",
        severity="heads",
        category="Taxonomy",
        summary="24 synonyms reference an accepted-name species that isn't present in the catalogue.",
        detail=(
            "A synonym is supposed to point at the currently-accepted name for that species. "
            "When the accepted name is missing, the synonym just floats — it can't be displayed "
            "under any species page. <em>(Count reported during the migration; these were "
            "set aside rather than imported.)</em>"
        ),
        action="Curator to either correct the target species or remove the synonym.",
    ),
    Finding(
        id=3,
        title="23 sub-specific entries whose parent species is missing",
        severity="heads",
        category="Taxonomy",
        summary="23 sub-specific entries (subspecies, forms, varieties) reference a parent species that isn't in the catalogue.",
        detail=(
            "These entries currently sit alone — there's no species page they can attach to. "
            "They are still in the dataset, but a visitor browsing by species wouldn't reach them. "
            "<em>(Count reported during the migration.)</em>"
        ),
        action="Curator to add the missing parent species, or move these entries to where they belong.",
    ),
    Finding(
        id=4,
        title="One species record is incomplete",
        severity="heads",
        category="Taxonomy",
        summary="A single species entry is missing the basic identity fields needed to display it.",
        detail=(
            "One row in the species table doesn't have its key identification fields and "
            "couldn't be shown in the catalogue. <em>(Reported once during the migration.)</em>"
        ),
        action="Curator to fill in the missing fields, or remove the entry if it was a mistake.",
    ),
    Finding(
        id=5,
        title="One specimen has no collection",
        severity="heads",
        category="Specimens",
        summary="A single specimen is not linked to any collecting event.",
        detail=(
            "Every specimen normally comes from a recorded collecting event "
            "(when, where, by whom). This one specimen exists in the catalogue "
            "but has no collecting event attached."
        ),
        metric_query="MATCH (s:Specimen:Entomology) WHERE NOT (s)-[:FROM_COLLECTION]->() RETURN count(s) AS n;",
        metric_label="specimen",
        action="Curator to attach the specimen to its collecting event (or remove if it was a duplicate).",
    ),
    Finding(
        id=6,
        title="4 identifications point at a missing species",
        severity="heads",
        category="Identifications",
        summary="Four identification records reference a species code that doesn't exist in the catalogue.",
        detail=(
            "An identification says \"this specimen was determined to be species X by person Y on date Z.\" "
            "For these four, species X is missing from the catalogue — so the identification is incomplete."
        ),
        metric_query="MATCH (d:Determination) WHERE NOT (d)-[:OF_TAXON]->() RETURN count(d) AS n;",
        metric_label="identifications",
        table_query=(
            "MATCH (d:Determination) WHERE NOT (d)-[:OF_TAXON]->()\n"
            "RETURN d.legacyKey AS legacy_key LIMIT 10;"
        ),
        table_columns=["legacy_key"],
        table_headers=["Identification reference"],
        action="Curator to add the missing species, or remove the identification if it was an error.",
    ),
    Finding(
        id=7,
        title="One locality was entered but never used",
        severity="info",
        category="Localities",
        summary="\"3 km E Jiliotupa\" (code COLJILI3) sits in the localities list with no specimens collected there.",
        detail=(
            "Could be a planned collecting trip that didn't happen, a typo on the locality code, "
            "or simply a placeholder. Worth a quick look from the domain expert. "
            "Its country field is just <code>\"M\"</code> — see Pattern A below."
        ),
        table_query=(
            "MATCH (l:Locality:Entomology) WHERE NOT ()-[:AT_LOCALITY]->(l)\n"
            "RETURN l.locallityCode AS code, l.country AS country, l.stateProvince AS state, l.site AS site;"
        ),
        table_columns=["code", "country", "state", "site"],
        table_headers=["Code", "Country", "State", "Site"],
        action="Decision: keep as-is, or remove. Domain expert review recommended.",
        crosslinks=[12, 15],
    ),
    Finding(
        id=8,
        title="19 image files are missing from disk",
        severity="action",
        category="Images",
        summary="19 catalogue entries reference image files that aren't actually on the file server — and 6 species lose all their images as a result.",
        detail=(
            "The catalogue knows these images <em>should</em> exist (filename and caption are recorded), "
            "but the underlying JPEG files aren't present on the file server. "
            "For 6 species, this means they have zero images available in the public catalogue — "
            "even though they appear to have images in their database record."
        ),
        metric_query="MATCH (i:Image) WHERE i.bytes = 0 OR i.checksum = '' RETURN count(i) AS n;",
        metric_label="missing image files",
        table_query=(
            "MATCH (t:Taxon)<-[:DEPICTS]-(i:Image)\n"
            "WITH t, count(i) AS total, sum(CASE WHEN i.bytes = 0 THEN 1 ELSE 0 END) AS missing\n"
            "WHERE total > 0 AND missing = total\n"
            "RETURN coalesce(t.scientificName, t.canonicalName, t.recordCode) AS species, total AS images_lost LIMIT 20;"
        ),
        table_columns=["species", "images_lost"],
        table_headers=["Species (all images missing)", "Images affected"],
        action="Recover image files from a backup if available; otherwise mark the affected species as having no photo in the public catalogue.",
    ),
    Finding(
        id=10,
        title="Some organisations look like duplicates of each other",
        severity="heads",
        category="Organisations",
        summary="Around six clusters of organisation entries appear to be the same real institution under slightly different spellings.",
        detail=(
            "Examples include \"Insect Collection Xavier University, Ohio\" (three spelling variants) "
            "and \"UNAM Instituto de Biolog<strong>í</strong>a\" vs \"UNAM Instituto de Biolog<strong>ia</strong>\" (with and without the accent). "
            "These are intentionally <em>not</em> merged automatically — a curator should confirm each merge so we don't combine two genuinely different institutions by mistake."
        ),
        metric_query=(
            "MATCH (o:Organization)\n"
            "WITH toLower(trim(coalesce(o.name,''))) AS norm, collect(o) AS grp\n"
            "WHERE size(grp) > 1 AND norm <> '' RETURN count(*) AS n;"
        ),
        metric_label="exact-name duplicate clusters",
        action="Curator-confirmed merges via the admin UI after launch.",
        crosslinks=[12],
    ),
    Finding(
        id=11,
        title="Two organisations have truncated names and no records attached",
        severity="heads",
        category="Organisations",
        summary="Two organisation entries look like data-entry mistakes — short or truncated names with nothing linked to them.",
        detail="Most likely safe to delete after a quick curator check.",
        metric_query="MATCH (o:Organization) WHERE NOT (o)--() RETURN count(o) AS n;",
        metric_label="orphan organisations",
        table_query="MATCH (o:Organization) WHERE NOT (o)--() RETURN o.name AS name;",
        table_columns=["name"],
        table_headers=["Organisation name"],
        action="Curator to confirm and remove.",
    ),
    Finding(
        id=12,
        title="Organisation country field — gaps and spelling drift",
        severity="heads",
        category="Organisations",
        summary="The country field on organisations has three separate issues: missing values, truncated values, and inconsistent spelling for the same country.",
        detail=(
            "<strong>(a)</strong> 9 organisations have an empty country.<br>"
            "<strong>(b)</strong> 2 organisations have <code>\"M\"</code> as the country — almost certainly a truncated <code>\"México\"</code>. "
            "Same issue appears in Finding #7 (a locality) and Finding #15 (a species distribution token). See Pattern A.<br>"
            "<strong>(c)</strong> \"México\" (8 organisations) and \"Mexico\" (1 organisation) — same country, different spelling."
        ),
        table_query=(
            "MATCH (o:Organization) WHERE o.country IS NOT NULL\n"
            "RETURN o.country AS country, count(o) AS orgs ORDER BY orgs DESC LIMIT 15;"
        ),
        table_columns=["country", "orgs"],
        table_headers=["Country value", "Organisations"],
        action="Normalise at the source: replace \"M\" and \"Mexico\" with \"México\"; backfill the 9 empty ones.",
        crosslinks=[7, 15],
    ),
    Finding(
        id=13,
        title="Several reference (bibliography) fields are mostly empty",
        severity="info",
        category="References",
        summary="Some bibliography fields are 100% empty across all references, others only apply to specific publication types.",
        detail=(
            "Some reference fields (like institution or editor) only make sense for certain "
            "kinds of publication — they're not really \"empty\", just inapplicable. Others "
            "are never used at all and could be removed from the data entry form."
        ),
        action="Drop the always-empty fields; keep the type-specific ones as optional.",
    ),
    Finding(
        id=14,
        title="27 references aren't cited anywhere",
        severity="info",
        category="References",
        summary="27 entries in the bibliography aren't referenced by any species, specimen, or identification.",
        detail=(
            "These could be deliberately-kept bibliography (background reading), or stale "
            "entries from earlier data entry. Domain decision."
        ),
        metric_query="MATCH (r:Reference) WHERE NOT (r)<-[:CITED_IN]-() RETURN count(r) AS n;",
        metric_label="uncited references",
        action="Decision: keep, or prune. Domain expert to choose.",
    ),
    Finding(
        id=15,
        title="4 species have \"M\" listed as a distribution location",
        severity="heads",
        category="Distribution",
        summary="Four species records list a single letter <code>\"M\"</code> in their distribution — almost certainly a truncated <code>\"México\"</code>.",
        detail=(
            "No country in the world has the country code <code>\"M\"</code>. This matches the same "
            "truncation pattern seen in Finding #7 (a locality) and Finding #12 (two organisations). "
            "Likely a copy-paste or encoding accident. See Pattern A below."
        ),
        metric_query="MATCH (a:Area {code:'M'})<-[:OCCURS_IN]-(t:Taxon) RETURN count(DISTINCT t) AS n;",
        metric_label="affected species",
        table_query=(
            "MATCH (a:Area {code:'M'})<-[:OCCURS_IN]-(t:Taxon)\n"
            "RETURN coalesce(t.scientificName, t.canonicalName, t.recordCode) AS species LIMIT 10;"
        ),
        table_columns=["species"],
        table_headers=["Affected species"],
        action="Replace \"M\" with \"México\" in the distribution field for these four species.",
        crosslinks=[7, 12],
    ),
    Finding(
        id=16,
        title="Some images share the same file across different species",
        severity="heads",
        category="Images",
        summary="Seven groups of images have identical file contents — most are harmless re-uploads, but at least one image is filed under two different species.",
        detail=(
            "The most striking case is an image filed under both <em>Corynellus lutescens</em> and "
            "<em>Anax amazili</em>. These are different genera, so at least one labelling is wrong. "
            "The other six groups appear to be the same photo uploaded multiple times for the "
            "same species — harmless but worth tidying up."
        ),
        table_query=(
            "MATCH (i:Image) WHERE i.checksum <> ''\n"
            "WITH i.checksum AS c, collect(i) AS imgs\n"
            "WHERE size(imgs) > 1\n"
            "RETURN substring(c,0,16) AS file_fingerprint, size(imgs) AS copies LIMIT 10;"
        ),
        table_columns=["file_fingerprint", "copies"],
        table_headers=["File fingerprint", "Copies"],
        action="Curator to review the cross-species duplicates; same-species duplicates can be deleted.",
    ),
    Finding(
        id=17,
        title="Three locality fields are never filled in",
        severity="info",
        category="Localities",
        summary="Three of the locality table's coordinate fields (alt-coordinate 1, 2, 3) are blank for every single one of the 81 locality records.",
        detail=(
            "These fields exist in the database but have never been used. Other coordinate fields "
            "(latitude, longitude, elevation, accuracy) are populated where expected — keep those."
        ),
        action="Remove the unused alt-coordinate fields from the data entry form.",
    ),
    Finding(
        id=18,
        title="Two collecting-event fields are never filled in; one is mostly empty",
        severity="info",
        category="Collecting events",
        summary="Across 7,152 collecting events: \"date-collect-end-flag\" and \"xy accuracy\" are 100% empty; \"source\" is empty 77% of the time.",
        detail=(
            "Two fields are completely unused. \"Source\" is used in fewer than one in four events — "
            "could be retired, or its meaning could be clarified and made consistent."
        ),
        action="Remove the two unused fields. Decide whether to retire or formalise \"source\".",
    ),
    Finding(
        id=19,
        title="Specimen fields — and a hidden surprise: two paratypes",
        severity="info",
        category="Specimens",
        summary="The \"storage\" field is empty for all 19,977 specimens. The \"type status\" field is empty for all but two specimens — and those two are paratypes!",
        detail=(
            "Two specimens (<code>BTCINS0010620</code> and <code>BTCINS0010621</code>) are marked "
            "as <strong>Paratipo</strong> — paratypes. Paratypes are scientifically irreplaceable: "
            "they are the reference specimens used when a species was first described. "
            "Even though the type-status field is almost entirely empty, it <strong>must</strong> "
            "be preserved because of these two specimens."
        ),
        table_query=(
            "MATCH (s:Specimen:Entomology) WHERE s.typeStatus IS NOT NULL AND s.typeStatus <> ''\n"
            "RETURN s.legacyKey AS specimen, s.typeStatus AS type_status LIMIT 10;"
        ),
        table_columns=["specimen", "type_status"],
        table_headers=["Specimen", "Type status"],
        action="Drop the always-empty \"storage\" field. KEEP \"type status\" because of the two paratypes.",
    ),
    Finding(
        id=20,
        title="4 specimen notes are completely blank",
        severity="heads",
        category="Specimens",
        summary="Four specimen notes were created but contain no text.",
        detail=(
            "Likely cases where a note flag was ticked but no comment was ever typed. "
            "Out of 56 specimen notes total, 4 are empty (7%)."
        ),
        metric_query="MATCH (n:Note:Entomology) WHERE n.text IS NULL OR n.text = '' RETURN count(n) AS n;",
        metric_label="empty notes",
        table_query=(
            "MATCH (s:Specimen:Entomology)-[:HAS_NOTE]->(n:Note:Entomology)\n"
            "WHERE n.text IS NULL OR n.text = ''\n"
            "RETURN s.legacyKey AS specimen, n.legacyKey AS note_id LIMIT 10;"
        ),
        table_columns=["specimen", "note_id"],
        table_headers=["Specimen", "Note ID"],
        action="Either delete the empty notes, or add the missing text if the curator remembers what they were about.",
    ),
]


# ---------------------------------------------------------------------------
# Per-entity emptiness scans — humanised field labels.
# ---------------------------------------------------------------------------

# Each entry is: (section title, internal label selector, [(prop, display_label), ...])
INVENTORIES: list[tuple[str, str, list[tuple[str, str]]]] = [
    ("Species & higher taxa", "Taxon", [
        ("scientificName", "Scientific name (with authorship)"),
        ("canonicalName", "Canonical name"),
        ("nameAuthorship", "Authorship"),
        ("rank", "Rank"),
        ("status", "Taxonomic status"),
        ("commonName", "Common name"),
        ("published", "Publication info"),
    ]),
    ("People", "Person", [
        ("firstName", "First name"),
        ("lastName", "Last name"),
        ("fullName", "Full name"),
        ("email", "Email"),
        ("phone", "Phone"),
        ("title", "Title"),
        ("address", "Address"),
        ("country", "Country"),
    ]),
    ("Groups", "Group", [
        ("name", "Name"),
        ("legacyShortName", "Short name (from legacy)"),
    ]),
    ("Organisations", "Organization", [
        ("name", "Name"),
        ("country", "Country"),
    ]),
    ("References (bibliography)", "Reference", [
        ("title", "Title"),
        ("authorVerbatim", "Authors (as written)"),
        ("editorVerbatim", "Editor (as written)"),
        ("journalOrEditedBook", "Journal or book"),
        ("volume", "Volume"),
        ("pages", "Pages"),
        ("year", "Year"),
        ("publisher", "Publisher"),
        ("placePublished", "Place published"),
        ("referenceType", "Reference type"),
        ("family", "Taxonomic family"),
        ("url", "URL"),
    ]),
    ("Localities", "Locality:Entomology", [
        ("country", "Country"),
        ("stateProvince", "State / Province"),
        ("district", "District"),
        ("name", "Site name"),
        ("latitude", "Latitude"),
        ("longitude", "Longitude"),
        ("elevation", "Elevation"),
        ("latLongAccuracy", "Lat/Lon accuracy"),
        ("altCoordinate1", "Alt-coordinate 1"),
        ("altCoordinate2", "Alt-coordinate 2"),
        ("altCoordinate3", "Alt-coordinate 3"),
    ]),
    ("Collecting events", "CollectionEvent:Entomology", [
        ("dateCollected", "Date collected"),
        ("dateCollEnd", "Date collected (end)"),
        ("dateCollFlag", "Date flag"),
        ("dateCollEndFlag", "Date end flag"),
        ("site", "Site"),
        ("method", "Method"),
        ("source", "Source"),
        ("xCoordinate", "X coordinate"),
        ("yCoordinate", "Y coordinate"),
        ("xyAccuracy", "XY accuracy"),
    ]),
    ("Specimens", "Specimen:Entomology", [
        ("abundance", "Abundance"),
        ("medium", "Preservation medium"),
        ("storage", "Storage"),
        ("typeStatus", "Type status"),
        ("stageSex", "Stage / sex"),
        ("datePrepared", "Date prepared"),
        ("datePrepFlag", "Date prepared flag"),
    ]),
    ("Identifications", "Determination", [
        ("date", "Date"),
        ("dateFlag", "Date flag"),
    ]),
    ("Images", "Image", [
        ("legacyFilename", "Original filename"),
        ("objectKey", "Storage location"),
        ("mime", "File type"),
        ("bytes", "File size"),
        ("checksum", "File fingerprint"),
        ("notes", "Caption / notes"),
    ]),
    ("Specimen notes", "Note:Entomology", [
        ("text", "Text"),
        ("by", "Recorded by"),
        ("date", "Date"),
    ]),
    ("Geographic areas", "Area", [
        ("scheme", "Scheme"),
        ("code", "Code"),
        ("name", "Name"),
        ("geometryGeojson", "Polygon geometry"),
    ]),
]


def run_inventory(label: str, props: list[tuple[str, str]]) -> list[dict[str, str]]:
    """Return per-field emptiness stats for `label`, with display labels merged in."""
    prop_names = [p[0] for p in props]
    props_lit = ",".join(f"'{p}'" for p in prop_names)
    query = (
        f"UNWIND [{props_lit}] AS p\n"
        f"MATCH (n:{label}) WITH p, count(n) AS total,\n"
        "  sum(CASE WHEN n[p] IS NULL OR n[p]='' THEN 1 ELSE 0 END) AS empty\n"
        "RETURN p, empty, total, round(100.0*empty/total,1) AS pct_empty\n"
        "ORDER BY pct_empty DESC, p;"
    )
    rows = cy(query)
    label_map = {p[0]: p[1] for p in props}
    for r in rows:
        raw = (r.get("p") or "").strip().strip('"')
        r["_display"] = label_map.get(raw, raw)
    return rows


# ---------------------------------------------------------------------------
# Global counts — kept simple, top-level numbers only.
# ---------------------------------------------------------------------------

DATASET_BUCKETS = [
    ("Species & taxa",            "MATCH (t:Taxon) RETURN count(t) AS n;",                                  "scientific names in the catalogue"),
    ("Specimens",                 "MATCH (s:Specimen) RETURN count(s) AS n;",                               "physical specimens"),
    ("Collecting events",         "MATCH (e:CollectionEvent) RETURN count(e) AS n;",                        "collecting events on record"),
    ("Localities",                "MATCH (l:Locality) RETURN count(l) AS n;",                               "geographic localities"),
    ("Identifications",           "MATCH (d:Determination) RETURN count(d) AS n;",                          "identification events"),
    ("Images",                    "MATCH (i:Image) RETURN count(i) AS n;",                                  "images in the catalogue"),
    ("People",                    "MATCH (p:Person) RETURN count(p) AS n;",                                 "people / collectors / researchers"),
    ("Organisations",             "MATCH (o:Organization) RETURN count(o) AS n;",                           "institutions / collections"),
    ("References",                "MATCH (r:Reference) RETURN count(r) AS n;",                              "bibliography entries"),
]


def dataset_stats() -> list[dict[str, str]]:
    out = []
    for label, q, descr in DATASET_BUCKETS:
        try:
            n = scalar(q, "n")
        except Exception:
            n = "?"
        out.append({"label": label, "n": n, "descr": descr})
    return out


# ---------------------------------------------------------------------------
# Rendering
# ---------------------------------------------------------------------------

def fmt_int(s: str) -> str:
    """Format a numeric string with thousands separators."""
    s = (s or "").strip().strip('"')
    try:
        return f"{int(s):,}"
    except (ValueError, TypeError):
        return s


def render_sample_table(rows: list[dict[str, str]], columns: list[str], headers: list[str]) -> str:
    if not rows:
        return '<p class="muted small">No matching records.</p>'
    head_cells = "".join(f"<th>{escape(h)}</th>" for h in (headers or columns))
    body_lines = []
    for row in rows:
        cells = []
        for c in columns:
            v = (row.get(c) or "").strip().strip('"')
            cells.append(f"<td>{escape(v)}</td>")
        body_lines.append(f"<tr>{''.join(cells)}</tr>")
    return f'<table class="data sample"><thead><tr>{head_cells}</tr></thead><tbody>{"".join(body_lines)}</tbody></table>'


def render_inventory_table(rows: list[dict[str, str]]) -> str:
    if not rows:
        return '<p class="muted small">No fields scanned.</p>'
    body = []
    for row in rows:
        pct_str = (row.get("pct_empty") or "0").strip().strip('"')
        try:
            pct_val = float(pct_str)
        except ValueError:
            pct_val = 0.0
        if pct_val >= 99.0:
            bar_class, status = "bar-full", "Never used"
        elif pct_val >= 50:
            bar_class, status = "bar-high", "Mostly empty"
        elif pct_val >= 10:
            bar_class, status = "bar-mid", "Often empty"
        else:
            bar_class, status = "bar-low", "Mostly filled"
        empty_n = fmt_int(row.get("empty", "0"))
        total_n = fmt_int(row.get("total", "0"))
        body.append(
            "<tr>"
            f"<td>{escape(row.get('_display','?'))}</td>"
            f"<td class='num'>{empty_n} / {total_n}</td>"
            f"<td class='num pct'><span class='bar {bar_class}' style='width:{min(pct_val,100):.1f}%'></span>"
            f"<span class='pct-label'>{pct_str}%</span></td>"
            f"<td><span class='status status-{bar_class}'>{status}</span></td>"
            "</tr>"
        )
    return (
        '<table class="data inventory">'
        '<thead><tr>'
        '<th>Field</th><th>Empty / total</th><th>Empty %</th><th>Status</th>'
        '</tr></thead>'
        f'<tbody>{"".join(body)}</tbody></table>'
    )


def render_finding(f: Finding) -> str:
    sev_color, sev_label, _ = SEVERITY_META[f.severity]
    metric_html = ""
    if f.metric_query:
        try:
            n = scalar(f.metric_query, f.metric_column)
            n_clean = fmt_int(n)
            metric_html = (
                f'<div class="metric">'
                f'<span class="metric-num">{escape(n_clean)}</span>'
                f'<span class="metric-label">{escape(f.metric_label)}</span>'
                f'</div>'
            )
        except Exception as e:
            metric_html = f'<div class="metric metric-err">query failed</div>'
            sys.stderr.write(f"  [finding #{f.id} metric error] {e}\n")

    table_html = ""
    if f.table_query:
        try:
            rows = cy(f.table_query)
            table_html = '<div class="table-wrap">' + render_sample_table(rows, f.table_columns, f.table_headers) + '</div>'
        except Exception as e:
            table_html = f'<p class="error">sample query failed</p>'
            sys.stderr.write(f"  [finding #{f.id} sample error] {e}\n")

    cross = ""
    if f.crosslinks:
        links = " · ".join(f'<a href="#finding-{i}">#{i}</a>' for i in f.crosslinks)
        cross = f'<div class="crosslinks">Related: {links}</div>'

    return f"""
    <section id="finding-{f.id}" class="finding card">
      <header class="finding-head">
        <span class="sev-chip" style="--sev:{sev_color}">{sev_label}</span>
        <span class="cat-chip">{escape(f.category)}</span>
        <h3>#{f.id:02d} · {escape(f.title)}</h3>
        {metric_html}
      </header>
      <p class="summary">{f.summary}</p>
      <p class="detail">{f.detail}</p>
      {table_html}
      <div class="action"><strong>Recommended:</strong> {escape(f.action)}</div>
      {cross}
    </section>
    """


def render_inventory_section(title: str, label: str, rows: list[dict[str, str]]) -> str:
    return f"""
    <section class="inv card">
      <header class="inv-head"><h3>{escape(title)}</h3></header>
      {render_inventory_table(rows)}
    </section>
    """


# ---------------------------------------------------------------------------
# Page template
# ---------------------------------------------------------------------------

CSS = r"""
:root {
  --lapis-100:#7CADDF; --lapis-300:#26619C; --lapis-500:#1C4773; --lapis-700:#081421;
  --fandango-100:#E39CCB; --fandango-300:#B53389; --fandango-500:#631C4B;
  --teal-100:#6EDDDD; --teal-300:#229393; --teal-500:#0E3E3E;
  --linbos-green:#3a9806;
  --ink:#0B1521; --surface:#0a0e17; --surface-2:#080c14;
  --text:#e2e8f0; --text-muted:#94a3b8; --text-dim:#64748b;
  --glass-bg:rgba(255,255,255,0.04); --glass-bd:rgba(255,255,255,0.08);
}
* { box-sizing: border-box; }
html,body { margin:0; padding:0; }
body {
  font-family: 'Inter', -apple-system, BlinkMacSystemFont, system-ui, sans-serif;
  background: var(--surface);
  color: var(--text);
  line-height: 1.6;
  font-size: 15px;
  background-image:
    radial-gradient(circle at 20% 10%, color-mix(in srgb, var(--lapis-300) 8%, transparent), transparent 60%),
    radial-gradient(circle at 80% 90%, color-mix(in srgb, var(--fandango-300) 6%, transparent), transparent 55%);
  background-attachment: fixed;
  min-height: 100vh;
}
code, pre { font-family: 'JetBrains Mono', 'SF Mono', Menlo, monospace; }
a { color: var(--lapis-100); text-decoration: none; }
a:hover { color: var(--fandango-100); }
.small { font-size: 12px; }
.muted { color: var(--text-muted); }

/* layout shell */
.shell {
  max-width: 1180px;
  margin: 0 auto;
  padding: 5.5rem 1.5rem 5rem;
}
@media (max-width: 768px) {
  .shell { padding: 4.5rem 1rem 3rem; }
}

/* sticky top bar */
.topbar {
  position: fixed; top: 0; left: 0; right: 0; z-index: 50;
  background: rgba(10,14,23,0.78);
  backdrop-filter: blur(16px) saturate(150%);
  -webkit-backdrop-filter: blur(16px) saturate(150%);
  border-bottom: 1px solid var(--glass-bd);
  padding: 0.7rem 1.5rem;
  display: flex; align-items: center; justify-content: space-between; gap:1rem;
}
.topbar .left { display:flex; align-items:center; gap:1rem; min-width: 0; }
.topbar .ouroflux-mark img { height: 22px; display:block; }
.topbar .divider { width:1px; height: 22px; background: var(--glass-bd); }
.topbar .title { font-size: 13px; color: var(--text-muted); letter-spacing: -0.01em; }
.topbar .title strong { color: var(--text); font-weight: 700; }
.topbar .right { display:flex; align-items:center; gap: 0.8rem; }
.topbar .right .stamp { color: var(--text-muted); font-size: 11px; font-family: 'JetBrains Mono', monospace; }
.topbar .linbos-mark {
  display:inline-flex; align-items:center;
  padding: 4px 10px;
  background: rgba(255,255,255,0.92);
  border-radius: 6px;
}
.topbar .linbos-mark img { height: 22px; width: auto; display:block; }

/* hero */
.hero { padding: 1.5rem 0 2.5rem; }
.hero .eyebrow {
  display:inline-block;
  padding: 4px 12px;
  background: color-mix(in srgb, var(--linbos-green) 18%, transparent);
  border: 1px solid color-mix(in srgb, var(--linbos-green) 32%, transparent);
  border-radius: 999px;
  font-family: 'JetBrains Mono', monospace;
  font-size: 11px; font-weight: 500; letter-spacing: 0.18em;
  color: var(--linbos-green);
  text-transform: uppercase;
}
.hero h1 {
  font-size: clamp(2rem, 4vw, 3rem);
  font-weight: 900;
  letter-spacing: -0.03em;
  line-height: 1.1;
  margin: 1rem 0 0.5rem;
}
.hero h1 .highlight {
  background: linear-gradient(135deg, var(--lapis-100), var(--fandango-100));
  -webkit-background-clip: text; background-clip: text;
  -webkit-text-fill-color: transparent;
}
.hero .lead {
  font-size: 17px;
  color: var(--text-muted);
  max-width: 65ch;
  margin-bottom: 1.5rem;
}
.hero .meta {
  display: flex; flex-wrap: wrap; gap: 0.5rem 1.4rem;
  font-size: 12px;
  color: var(--text-dim);
}
.hero .meta .kv .k { color: var(--text-muted); margin-right: 0.4em; font-family:'JetBrains Mono',monospace; letter-spacing: 0.1em; text-transform: uppercase; font-size: 10px; }
.hero .meta .kv .v { color: var(--lapis-100); font-family:'JetBrains Mono',monospace; }

/* nav rail */
.toc {
  display:flex; flex-wrap:wrap; gap: 0.4rem;
  margin: 0 0 2rem 0;
  padding: 0.75rem;
  border-radius: 1rem;
  background: var(--glass-bg);
  border: 1px solid var(--glass-bd);
}
.toc a {
  font-size: 12px;
  padding: 4px 12px;
  border-radius: 999px;
  background: rgba(255,255,255,0.03);
  border: 1px solid transparent;
  font-weight: 500;
}
.toc a:hover {
  background: color-mix(in srgb, var(--lapis-300) 25%, transparent);
  border-color: color-mix(in srgb, var(--lapis-300) 40%, transparent);
}

/* section heads */
.section-head { margin: 3rem 0 1rem; }
.section-head h2 {
  font-size: 26px; font-weight: 800; letter-spacing: -0.03em;
  margin: 0 0 0.25rem;
}
.section-head .lede { color: var(--text-muted); max-width: 65ch; }

/* cards */
.card {
  background: var(--glass-bg);
  border: 1px solid var(--glass-bd);
  backdrop-filter: blur(16px) saturate(150%);
  -webkit-backdrop-filter: blur(16px) saturate(150%);
  border-radius: 1.25rem;
  padding: 1.5rem;
  margin-bottom: 1.1rem;
  box-shadow: 0 24px 64px -32px rgba(9, 36, 45, 0.35);
}

/* findings */
.finding-head {
  display: grid;
  grid-template-columns: auto auto 1fr auto;
  gap: 0.5rem 0.75rem;
  align-items: center;
  margin-bottom: 0.5rem;
}
.finding-head h3 {
  font-size: 18px; font-weight: 800; letter-spacing: -0.02em;
  margin: 0; grid-column: 1 / -1;
}
@media (min-width: 720px) {
  .finding-head h3 { grid-column: 3 / 4; }
}
.sev-chip {
  display:inline-flex; align-items:center; padding: 3px 10px;
  border-radius: 999px;
  background: color-mix(in srgb, var(--sev) 22%, transparent);
  border: 1px solid color-mix(in srgb, var(--sev) 50%, transparent);
  color: var(--sev);
  font-size: 11px; font-weight: 700; letter-spacing: 0.03em;
}
.cat-chip {
  display:inline-flex; align-items:center; padding: 3px 10px;
  border-radius: 999px;
  background: rgba(255,255,255,0.04);
  border: 1px solid rgba(255,255,255,0.08);
  font-size: 11px; font-weight: 600;
  color: var(--text-muted);
}

.metric {
  display: flex; flex-direction: column; align-items: flex-end;
  line-height: 1;
}
.metric-num {
  font-size: 30px; font-weight: 900; letter-spacing: -0.03em;
  background: linear-gradient(135deg, var(--lapis-100), var(--fandango-100));
  -webkit-background-clip: text; background-clip: text;
  -webkit-text-fill-color: transparent;
  font-feature-settings: 'tnum';
}
.metric-label {
  font-size: 10px; letter-spacing: 0.08em; color: var(--text-muted);
  text-transform: uppercase;
  margin-top: 4px;
  font-weight: 600;
}
.metric-err { color: var(--fandango-100); font-size: 11px; font-weight: 600; }
.summary { font-size: 15px; color: var(--text); margin: 0.5rem 0; }
.detail { color: var(--text-muted); font-size: 14px; margin: 0.5rem 0; }
.action {
  margin-top: 0.9rem;
  padding: 0.7rem 1rem;
  border-left: 3px solid var(--linbos-green);
  background: color-mix(in srgb, var(--linbos-green) 10%, transparent);
  border-radius: 8px;
  font-size: 13px;
  color: var(--text);
}
.action strong { color: var(--linbos-green); font-weight: 700; }
.crosslinks {
  margin-top: 0.6rem;
  font-size: 11px;
  color: var(--text-muted);
}
.crosslinks a {
  display:inline-block;
  padding: 1px 8px;
  background: rgba(255,255,255,0.04);
  border-radius: 4px;
  font-family: 'JetBrains Mono', monospace;
}

/* tables */
.table-wrap { overflow-x: auto; margin: 0.9rem 0; }
table.data {
  width: 100%;
  border-collapse: collapse;
  font-size: 13px;
}
table.data th, table.data td {
  text-align: left;
  padding: 7px 10px;
  border-bottom: 1px solid var(--glass-bd);
  vertical-align: middle;
}
table.data thead th {
  color: var(--text-muted);
  font-weight: 600;
  letter-spacing: 0.06em;
  text-transform: uppercase;
  font-size: 10px;
}
table.data td.num { text-align: right; font-feature-settings: 'tnum'; font-family: 'JetBrains Mono', monospace; font-size: 12px; }
table.data tbody tr:hover { background: rgba(124,173,223,0.04); }
table.sample { font-family: 'JetBrains Mono', monospace; font-size: 12px; }

/* inventory bar */
table.inventory td.pct { position: relative; min-width: 160px; }
.bar { display:inline-block; height: 6px; border-radius: 4px; vertical-align: middle; margin-right: 8px; }
.bar-low { background: var(--teal-300); }
.bar-mid { background: var(--lapis-300); }
.bar-high { background: var(--fandango-300); }
.bar-full { background: var(--fandango-100); }
.pct-label { font-size: 11px; color: var(--text); }
.status {
  display:inline-block;
  padding: 2px 9px;
  font-size: 10px;
  font-weight: 700;
  letter-spacing: 0.04em;
  border-radius: 999px;
  text-transform: uppercase;
}
.status-bar-low  { color: var(--teal-100);       background: color-mix(in srgb, var(--teal-300) 18%, transparent); }
.status-bar-mid  { color: var(--lapis-100);      background: color-mix(in srgb, var(--lapis-300) 18%, transparent); }
.status-bar-high { color: var(--fandango-100);   background: color-mix(in srgb, var(--fandango-300) 20%, transparent); }
.status-bar-full { color: var(--fandango-100);   background: color-mix(in srgb, var(--fandango-100) 22%, transparent); }

/* legend */
.legend {
  display:flex; flex-wrap: wrap; gap: 0.6rem;
  margin-bottom: 1.5rem;
}
.legend .item {
  display:inline-flex; align-items:center; gap: 0.5rem;
  font-size: 12px; color: var(--text);
  padding: 4px 12px;
  background: var(--glass-bg);
  border: 1px solid var(--glass-bd);
  border-radius: 999px;
}
.legend .dot { width: 10px; height: 10px; border-radius: 999px; }
.legend .name { color: var(--text); font-weight: 600; }
.legend .what { color: var(--text-muted); font-size: 11px; }

/* dataset stats grid */
.stats {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(190px, 1fr));
  gap: 0.85rem;
  margin-bottom: 1.5rem;
}
.stat {
  padding: 1.1rem 1.2rem;
  background: var(--glass-bg);
  border: 1px solid var(--glass-bd);
  border-radius: 1rem;
}
.stat .k {
  font-size: 11px; letter-spacing: 0.04em; color: var(--text-muted);
  text-transform: uppercase; font-weight: 600;
}
.stat .v {
  font-size: 28px; font-weight: 800; letter-spacing: -0.02em;
  margin-top: 4px;
  font-feature-settings: 'tnum';
  background: linear-gradient(135deg, var(--lapis-100), var(--teal-100));
  -webkit-background-clip: text; background-clip: text;
  -webkit-text-fill-color: transparent;
}
.stat .descr {
  font-size: 11px; color: var(--text-dim);
  margin-top: 4px;
  line-height: 1.4;
}

/* inventory layout */
.inv-head h3 { margin: 0; font-size: 18px; font-weight: 800; letter-spacing: -0.02em; }
.inv .data { margin-top: 0.75rem; }

/* systemic patterns */
.pattern {
  padding: 1rem 1.25rem;
  background: rgba(0,0,0,0.2);
  border-left: 3px solid var(--fandango-100);
  border-radius: 8px;
  margin-bottom: 0.85rem;
}
.pattern h4 { margin: 0 0 0.4rem; font-size: 15px; font-weight: 700; }
.pattern p { margin: 0.25rem 0; color: var(--text-muted); font-size: 13px; }

/* footer */
.foot {
  margin-top: 4rem;
  padding-top: 2rem;
  border-top: 1px solid var(--glass-bd);
  color: var(--text-muted);
  font-size: 12px;
}
.foot .credit {
  display: flex; gap: 1rem;
  align-items: flex-start;
  background: color-mix(in srgb, var(--linbos-green) 6%, transparent);
  border: 1px solid color-mix(in srgb, var(--linbos-green) 22%, transparent);
  padding: 1rem 1.25rem;
  border-radius: 0.85rem;
  margin-bottom: 1rem;
}
.foot .credit img {
  height: 44px; width: auto;
  padding: 6px 10px;
  background: rgba(255,255,255,0.94);
  border-radius: 6px;
  flex-shrink: 0;
}
.foot .credit .label {
  font-size: 10px; letter-spacing: 0.18em;
  color: var(--linbos-green);
  text-transform: uppercase;
  font-weight: 700;
  display: block;
  margin-bottom: 0.3rem;
}
.foot .credit .text { color: var(--text); font-size: 13px; line-height: 1.55; }

p.error { color: var(--fandango-100); font-size: 12px; }
"""


def render_legend() -> str:
    items = []
    descrs = {
        "action": "Decision required before launch",
        "heads":  "Worth a curator's look",
        "info":   "FYI — minor or already decided",
        "good":   "Confirmed clean",
    }
    # Order matters — surface action items first.
    for key in ("action", "heads", "info", "good"):
        color, label, _ = SEVERITY_META[key]
        items.append(
            f'<span class="item">'
            f'<span class="dot" style="background:{color}"></span>'
            f'<span class="name">{label}</span>'
            f'<span class="what">— {descrs[key]}</span>'
            f'</span>'
        )
    return '<div class="legend">' + "".join(items) + '</div>'


def render_toc() -> str:
    links = [
        '<a href="#dataset">The dataset</a>',
        '<a href="#findings">Findings</a>',
        '<a href="#completeness">Field completeness</a>',
        '<a href="#patterns">Recurring patterns</a>',
    ]
    return '<nav class="toc">' + " · ".join(links) + '</nav>'


def render_dataset_stats(stats: list[dict[str, str]]) -> str:
    cards = []
    for s in stats:
        n = fmt_int(s["n"])
        cards.append(
            f'<div class="stat">'
            f'<div class="k">{escape(s["label"])}</div>'
            f'<div class="v">{n}</div>'
            f'<div class="descr">{escape(s["descr"])}</div>'
            f'</div>'
        )
    return '<div class="stats">' + "".join(cards) + '</div>'


def render_patterns() -> str:
    return """
    <div class="pattern">
      <h4>Pattern A — \"M\" appears in place of \"México\"</h4>
      <p>The single character <strong>M</strong> shows up as a country / region value in three different
         places: <a href="#finding-7">Finding #7</a> (one locality), <a href="#finding-12">Finding #12</a>
         (two organisations) and <a href="#finding-15">Finding #15</a> (four species' distribution).
         All three look like the same truncation accident — somewhere along the way, "México" got cut
         to just its first letter. Fixing it at the source once would clear all three findings.</p>
    </div>
    <div class="pattern">
      <h4>Pattern B — Same name written more than one way</h4>
      <p>Several institutions and the country "México" appear under slightly different spellings
         (extra spaces, accents present or missing, abbreviated vs full). This shows up in
         <a href="#finding-10">Finding #10</a> (organisation names) and the México/Mexico split in
         <a href="#finding-12">Finding #12</a>. The fix is curator-confirmed merges — we deliberately
         don't merge automatically in case two genuinely different things share a similar name.</p>
    </div>
    <div class="pattern">
      <h4>Pattern C — Fields that were never used</h4>
      <p>Some columns exist in the database but have never been filled in.
         <a href="#finding-17">Finding #17</a> (three locality fields),
         <a href="#finding-18">Finding #18</a> (two collecting-event fields) and the "storage" field
         on specimens (<a href="#finding-19">Finding #19</a>) are all candidates to retire.
         <strong>Important exception:</strong> the "type status" field on specimens is also nearly
         empty, <em>but</em> the two specimens that <em>do</em> have a value are paratypes — keep that field.</p>
    </div>
    """


def render_html(
    *, dataset_stats_html: str, findings_html: str, inventories_html: str,
    snapshot: str, git_commit: str, total_findings: int,
) -> str:
    toc = render_toc()
    legend = render_legend()
    patterns = render_patterns()

    # Severity counts for the hero meta line.
    sev_counts: dict[str, int] = {"action": 0, "heads": 0, "info": 0, "good": 0}
    for f in FINDINGS:
        sev_counts[f.severity] = sev_counts.get(f.severity, 0) + 1

    return f"""<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<title>BMS · Catalogue data-quality report</title>
<link rel="preconnect" href="https://fonts.googleapis.com" />
<link rel="preconnect" href="https://fonts.gstatic.com" crossorigin />
<link href="https://fonts.googleapis.com/css2?family=Inter:wght@400;500;600;700;800;900&family=JetBrains+Mono:wght@400;500;600&display=swap" rel="stylesheet" />
<style>{CSS}</style>
</head>
<body>

<div class="topbar">
  <div class="left">
    <span class="ouroflux-mark"><img src="{OUROFLUX_LOGO_SRC}" alt="Ouroflux" /></span>
    <span class="divider"></span>
    <span class="title"><strong>BMS</strong> · catalogue data-quality report</span>
  </div>
  <div class="right">
    <span class="stamp">{escape(snapshot)} UTC</span>
    <span class="linbos-mark"><img src="{LINBOS_LOGO_SRC}" alt="Linbos · CerambicidosMexico" /></span>
  </div>
</div>

<div class="shell">

  <section class="hero" id="dataset">
    <span class="eyebrow">Catalogue · Linbos / CerambicidosMexico</span>
    <h1>How <span class="highlight">clean</span> is the catalogue right now?</h1>
    <p class="lead">
      A snapshot of every data-quality issue currently visible in the catalogue, taken straight from
      the live database at the time this report was generated. Each finding shows the affected count,
      a sample of the affected records, and a clear recommended next step.
    </p>
    <div class="meta">
      <span class="kv"><span class="k">Snapshot</span><span class="v">{escape(snapshot)} UTC</span></span>
      <span class="kv"><span class="k">Action items</span><span class="v">{sev_counts['action']}</span></span>
      <span class="kv"><span class="k">Heads-up items</span><span class="v">{sev_counts['heads']}</span></span>
      <span class="kv"><span class="k">Informational</span><span class="v">{sev_counts['info']}</span></span>
    </div>
  </section>

  {toc}

  <div class="section-head">
    <h2>The dataset at a glance</h2>
    <p class="lede">Top-line counts for the main parts of the catalogue.</p>
  </div>
  {dataset_stats_html}

  <div class="section-head" id="findings">
    <h2>Findings</h2>
    <p class="lede">{total_findings} data-quality observations. Each one was found by automated checks against the live catalogue.</p>
  </div>
  {legend}
  {findings_html}

  <div class="section-head" id="completeness">
    <h2>Field completeness, by section</h2>
    <p class="lede">For each section of the catalogue, how often is each field filled in? This helps decide which fields to retire, which to make required, and which to leave as-is.</p>
  </div>
  {inventories_html}

  <div class="section-head" id="patterns">
    <h2>Recurring patterns</h2>
    <p class="lede">A few issues show up in more than one finding. Fixing the underlying pattern fixes several findings at once.</p>
  </div>
  {patterns}

  <footer class="foot">
    <div class="credit">
      <img src="{LINBOS_LOGO_SRC}" alt="Linbos" />
      <div>
        <span class="label">Dataset provenance</span>
        <div class="text">
          Catalogue data — <strong>Linbos.net</strong> / <strong>CerambicidosMexico.net</strong> — hosted at the
          <strong>Instituto de Biología, Universidad Nacional Autónoma de México (UNAM)</strong>,
          with support from DGAPA‑UNAM and CONACYT.<br>
          Responsable: Felipe A. Noguera (<a href="mailto:fnoguera@unam.mx">fnoguera@unam.mx</a>).
        </div>
      </div>
    </div>
    <p>Snapshot generated {escape(snapshot)} UTC · Re-run any time to refresh against the latest catalogue contents.</p>
  </footer>

</div>
</body>
</html>
"""


# ---------------------------------------------------------------------------
# main
# ---------------------------------------------------------------------------

def main() -> int:
    print(f"→ generating {OUT_FILE.relative_to(ROOT)}")
    snapshot = datetime.now(timezone.utc).strftime("%Y-%m-%d %H:%M:%S")
    try:
        git_commit = subprocess.check_output(
            ["git", "rev-parse", "--short", "HEAD"], cwd=ROOT, text=True
        ).strip()
    except subprocess.CalledProcessError:
        git_commit = "unknown"

    print("  · dataset stats")
    stats = dataset_stats()
    dataset_stats_html = render_dataset_stats(stats)

    findings_html = []
    for f in FINDINGS:
        print(f"  · finding #{f.id} — {f.title}")
        findings_html.append(render_finding(f))

    inventories_html = []
    for title, label, props in INVENTORIES:
        print(f"  · completeness — {title}")
        try:
            rows = run_inventory(label, props)
        except Exception as e:
            sys.stderr.write(f"    [error] {e}\n")
            inventories_html.append(
                f'<section class="inv card"><h3>{escape(title)}</h3>'
                f'<p class="error">query failed</p></section>'
            )
            continue
        inventories_html.append(render_inventory_section(title, label, rows))

    html = render_html(
        dataset_stats_html=dataset_stats_html,
        findings_html="\n".join(findings_html),
        inventories_html="\n".join(inventories_html),
        snapshot=snapshot,
        git_commit=git_commit,
        total_findings=len(FINDINGS),
    )

    OUT_FILE.parent.mkdir(parents=True, exist_ok=True)
    OUT_FILE.write_text(html, encoding="utf-8")
    print(f"✓ wrote {OUT_FILE.relative_to(ROOT)} ({len(html):,} bytes)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
