---
title: "DES-003: Media & File Management (Feature)"
date: 2026-05-18
status: draft
iteration: 2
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
  - 2026-05-19 (v2): **Watermarking de-scoped from the BMS backend** — treated as
    client-side branding (assumed; not IP-protection). Backend serves clean canonical
    bytes + per-project branding metadata; no server-side compositing. DM-Q6 watermark
    A/B/C fork **resolved (deferred)**; analysis kept for history. Doc scope narrows to
    storage / size-renditions / serving / legacy FS→S3. Revisit only under an
    image-access-protection requirement.
---

# DES-003: Media & File Management (Feature)

## Overview

A dedicated feature design for everything *binary* about media: object storage layout,
upload, serving, image **size-renditions**, CDN, presigned-URL policy, and the one-time
**legacy filesystem → S3 migration**. The **graph model** for media (the `:Image` node and
its edges) stays in [DES-002](DES-002-graph-data-model.md) — this document owns the bytes,
not the nodes.

**Watermarking is out of scope (v2 decision).** The legacy per-project watermark
(`linbos_logo` vs `ceramex_logo`) is treated as **client-side branding**: the BMS backend
stores and serves **clean canonical bytes** and exposes per-project branding metadata via
the API; any watermark overlay is the consuming frontend's responsibility (public catalog,
Phase-D admin). This assumes the intent is branding, not IP-protection; if an
image-access-protection requirement later emerges, the backend's role would be
access-controlled serving (private bucket, short-TTL presigned URLs) — still not pixel
compositing. The A/B/C analysis below is retained for history.

## Goals

1. Replace legacy container-filesystem media with **S3-compatible object storage** (private
   bucket; MinIO for local dev), app-mediated access.
2. A clear **REST** surface (under the single axum front door) for upload and read.
3. Expose **per-project branding metadata** (logo/URL/credit) via the API for client-side
   rendering — no server-side watermark compositing.
4. A migration path that moves existing `media/images/` files to S3 without loss.

## Non-Goals

- The `:Image` graph model and its edges (`DEPICTS`, `PHOTOGRAPHED_BY`) — owned by DES-002.
- GraphQL media types — media bytes are REST, not GraphQL (DES-001).
- Server-side watermark compositing — client-side branding (v2 decision).

## Resolved — watermark de-scoped (was DM-Q6); rendition strategy still open

**Watermark: RESOLVED (v2) — client-side branding, out of backend scope.** The backend
never composites watermarks. It stores originals + **unwatermarked** size renditions and
serves clean bytes; per-project branding is API metadata rendered by the frontend. Revisit
only under an explicit image-access-protection requirement.

*Superseded server-side options (kept for history):* ~~A — pre-generate watermarked sizes
at upload~~; ~~B — on-the-fly resize+watermark per request~~; ~~C — hybrid: store
unwatermarked renditions, watermark on read with CDN keyed on `imageId+size+project`~~.
(C minus its watermark step **is** the chosen storage shape: original + unwatermarked
renditions.)

**Still open (backend, rendition only):** CDN (e.g. CloudFront) in front of the media
routes; S3 bucket/key layout; presigned-URL TTL; rendition sizes (legacy
thumb/middle/complete).

## Surface (to be detailed)

- `POST /media` — multipart upload → S3; returns the `objectKey` linked to an `:Image`.
- `GET /media/{imageId}/{size}` — presigned redirect (or proxied stream) of the **clean**
  rendition; project-independent. Per-project branding comes from API metadata, not pixels.
- Health/ops as needed.

## Migration (coordinates with DES-001 Phase B)

Bulk-upload existing `media/images/` files to S3 keyed by `imageId`, checksum-verify, and
map legacy `_images._file` → `:Image.objectKey`. Runs inside the disposable `app migrate`
media step.

## Open Questions

1. ~~Watermark strategy A / B / C~~ — **resolved (v2): client-side branding, out of
   backend scope.**
2. CDN: CloudFront (or none) in front of the media routes.
3. S3 bucket/key layout and presigned-URL TTL.
4. Rendition sizes — keep legacy thumb/middle/complete, or revisit.

## Related Documents

- [DES-001 — Foundational Architecture](DES-001-foundational-architecture.md)
- [DES-002 — Graph Data Model](DES-002-graph-data-model.md) (owns the `:Image` model)
