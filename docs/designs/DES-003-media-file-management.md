---
title: "DES-003: Media & File Management (Feature)"
date: 2026-05-18
status: draft
iteration: 1
author: Esteban Dorador
tags: [design, bms, media, s3, watermark, file-management, feature]
priority: medium
related_adrs: []
related_designs: [DES-001, DES-002]
changelog:
  - 2026-05-18 (v1): Created as a dedicated feature design — media object storage,
    upload/serving, per-project watermarking, renditions, CDN, and legacy
    filesystem→S3 migration. Pulled out of the DES-002 Media concern (which now keeps
    only the `:Image` graph model and points here).
---

# DES-003: Media & File Management (Feature)

## Overview

A dedicated feature design for everything *binary* about media: object storage layout,
upload, serving, **per-project watermarking**, image renditions, CDN, presigned-URL policy,
and the one-time **legacy filesystem → S3 migration**. The **graph model** for media (the
`:Image` node and its edges) stays in [DES-002](DES-002-graph-data-model.md) — this
document owns the bytes, not the nodes.

This is split out because watermarking is non-trivial (the legacy watermark **logo is
per-project** — `linbos_logo` vs `ceramex_logo`) and interacts with caching/CDN and the
migration; it deserves its own feature, design task, and Trello card rather than living as
an open question buried in the data model.

## Goals

1. Replace legacy container-filesystem media with **S3-compatible object storage** (private
   bucket; MinIO for local dev), app-mediated access.
2. A clear **REST** surface (under the single axum front door) for upload and read.
3. Correct **per-project watermarking** (logo/URL/photographer) at the required sizes.
4. A migration path that moves existing `media/images/` files to S3 without loss.

## Non-Goals

- The `:Image` graph model and its edges (`DEPICTS`, `PHOTOGRAPHED_BY`) — owned by DES-002.
- GraphQL media types — media bytes are REST, not GraphQL (DES-001).

## Open decision — watermark / rendition strategy (was DM-Q6)

The genuine fork, driven by the **per-project logo**:

- **A — Pre-generate at upload.** All watermarked sizes baked to S3. Cheap CDN reads; but a
  multi-project image needs multiple baked variants and a logo change reprocesses the
  bucket.
- **B — On-the-fly on read.** Store original only; resize+watermark per request.
  Legacy-faithful, per-project-correct, compute per request (CDN-mitigated).
- **C — Hybrid (leaning).** Store original + **unwatermarked** size renditions; apply the
  per-project watermark on read with CDN/edge caching keyed on `imageId+size+project`; a
  logo change is a cache invalidation, no bucket reprocessing.

Sub-decisions to settle here: CDN (e.g. CloudFront) in front of the media routes;
S3 bucket/key layout; presigned-URL TTL; rendition sizes (legacy thumb/middle/complete).

## Surface (to be detailed)

- `POST /media` — multipart upload → S3; returns the `objectKey` linked to an `:Image`.
- `GET /media/{imageId}/{size}` — presigned redirect or proxied/watermarked stream,
  scoped by project for the correct logo.
- Health/ops as needed.

## Migration (coordinates with DES-001 Phase B)

Bulk-upload existing `media/images/` files to S3 keyed by `imageId`, checksum-verify, and
map legacy `_images._file` → `:Image.objectKey`. Runs inside the disposable `app migrate`
media step.

## Open Questions

1. Watermark/rendition strategy A / B / **C (leaning)**.
2. CDN: CloudFront (or none) in front of the media routes.
3. S3 bucket/key layout and presigned-URL TTL.
4. Rendition sizes — keep legacy thumb/middle/complete, or revisit.

## Related Documents

- [DES-001 — Foundational Architecture](DES-001-foundational-architecture.md)
- [DES-002 — Graph Data Model](DES-002-graph-data-model.md) (owns the `:Image` model)
