---
title: "DES-008: Multi-Modal Media — Polymorphic Model & API"
date: 2026-05-22
status: draft
iteration: 1
author: Esteban Dorador
tags: [design, bms, media, polymorphic, image, audio, video, 3d, phase-c, epic002, f4]
priority: medium
related_adrs: []
related_designs: [DES-001, DES-002, DES-004]
supersedes: [DES-003]
changelog:
  - 2026-05-22 (v1): Initial draft. Generalises DES-003 (image-only)
    into a **polymorphic `:Media` model with type-specific labels**
    (`:Image`, `:Audio`, `:Video`, `:Model3D`) and a corresponding
    GraphQL `Media` interface with concrete subtypes. **Scope of v1
    is the model and API semantics, not implementation of every type:**
    image is the only concrete media that ships in v1 (carries over
    every DES-003 decision); audio / video / 3D model get the
    architectural seat at the table so adding them later is mechanical.
    REST surface generalises from `/v1/media/{imageId}/{size}` to
    `/v1/media/{mediaId}/...` with type-specific variant semantics.
    Storage layout extends DES-003's ULID-keyed prefix to a per-type
    prefix (`originals/image/...`, future `originals/audio/...`).
    Transcoding / streaming / preview-generation pipelines sketched
    as extension points only — no implementation in v1.
---

# DES-008: Multi-Modal Media — Polymorphic Model & API

> **History:** DES-008 supersedes [DES-003 — Media & File Management](DES-003-media-file-management.md).
> DES-003's image-specific decisions (ULID-keyed S3 paths,
> presigned-redirect serving, stable-re-run preserved `imageId` map,
> watermarking out of scope) are preserved here as the concrete
> `:Image` instantiation of the broader polymorphic model. Image
> behaviour shipped in v1 doesn't change.

## Overview

BMS's media surface needs to handle more than images. Specimens come
with photographs (image), behavioural recordings (audio), field
footage (video), and increasingly with structured-light scans /
photogrammetry (3D models). DES-003 designed the image case in
detail — DES-008 lifts that into a **polymorphic model** so the
other three types drop in mechanically when they're needed, without
schema migration or breaking changes.

**DES-008's v1 scope is deliberately narrow on implementation**:

- The **data model** is polymorphic from day one (`:Media` umbrella
  + per-type label).
- The **GraphQL contract** is polymorphic from day one (`Media`
  interface + concrete `ImageMedia` / `AudioMedia` / `VideoMedia` /
  `Model3DMedia` types).
- The **REST surface** is uniform from day one
  (`/v1/media/{mediaId}` accepts any media type; type-specific
  sub-routes are reserved).
- **Only image is fully implemented in v1.** Audio / video / 3D
  routes return `415 Unsupported Media Type` (or analogous
  GraphQL error) for any operation that would require a transcoding
  pipeline. The pipeline itself, streaming protocols, and
  preview-generation workers are designed as extension points but
  not built.

This means F4 ships **a media REST + GraphQL surface that already
speaks `Media`** — when the curator team uploads a beetle stridulation
recording in six months, the API doesn't change shape, just gains an
`AudioMedia` implementation.

## Scope

- The polymorphic graph data model (`:Media` umbrella label,
  per-type sub-labels) — extends DES-002 principle 7 (`:Label` +
  `:Subdiscipline-marker` style).
- The GraphQL contract — `Media` interface, `MediaType` enum,
  concrete per-type implementations, polymorphic edges
  (`:DEPICTS`, future `:DESCRIBES_AUDIO`, etc., generalised).
- The REST surface — `/v1/media/{mediaId}` + type-specific extensions
  (e.g. `/v1/media/{imageId}/{size}` for image renditions).
- Storage layout — per-type S3 prefix structure that scales to all
  four types.
- Upload semantics — `POST /v1/media` content-type negotiation +
  per-type / per-role size limits.
- Image-specific implementation (carries forward DES-003 v4
  decisions verbatim).
- Audio / video / 3D model **architectural seats**: where they hook
  in, what they need that image doesn't.
- Transcoding / streaming / preview-generation pipelines — sketched
  as future work with clear extension points.

## Non-Goals

- **Transcoding implementation in v1.** Audio variants, video
  HLS/DASH playlists, 3D LOD generation — all deferred. The graph
  model can record the existence of these derived assets; producing
  them requires worker infrastructure we're not building yet.
- **Streaming protocols (HLS / DASH / WebRTC).** Sketched as the
  natural delivery mechanism for video and possibly audio; not
  implemented.
- **CDN integration.** Same status as DES-003 — deferred to Phase D
  when traffic warrants.
- **Adaptive bitrate / quality switching.** Out of scope until
  video is actually served.
- **Search across media metadata** (full-text on captions, EXIF
  exploration, etc.). Could be valuable; not in this design.
- **Watermarking / IP-protection compositing.** Inherited from
  DES-003 v2 decision — client-side branding, no server-side
  compositing.
- **Live media** (RTMP ingest, real-time recording uploads). Not
  applicable to the catalogue workflow.

## The polymorphic model

### Graph layer

```cypher
// every media node carries the umbrella label + a type-specific label.
(:Media:Image    {mediaId, mediaType: 'IMAGE',    mime, bytes, checksum, ...})
(:Media:Audio    {mediaId, mediaType: 'AUDIO',    mime, bytes, checksum, durationMs, ...})
(:Media:Video    {mediaId, mediaType: 'VIDEO',    mime, bytes, checksum, durationMs, width, height, ...})
(:Media:Model3D  {mediaId, mediaType: 'MODEL_3D', mime, bytes, checksum, format: 'gltf' | 'usdz' | 'obj' | ..., ...})
```

The umbrella `:Media` label lets generic queries reach every media
record uniformly (`MATCH (m:Media) WHERE m.mediaId = $id` works
regardless of type). The per-type label drives the GraphQL concrete
type and the asset-handling code path.

This mirrors DES-002 principle 7 (`:Specimen:Entomology`,
`:Locality:Entomology`) — common umbrella for cross-cutting queries,
namespaced labels for type-specific work.

**Shared properties on every `:Media` node** (the contract):

| Property | Purpose |
|---|---|
| `mediaId` | ULID surrogate (DES-002 principle 1) |
| `mediaType` | enum string mirror of the type label, for queries that don't want to inspect labels |
| `mime` | RFC 6838 media type (`image/jpeg`, `audio/ogg`, `video/mp4`, `model/gltf+json`) |
| `bytes` | size in bytes of the *original* asset |
| `checksum` | sha256 of the original bytes |
| `objectKey` | S3 key relative to the bucket root (see Storage layout below) |
| `mediaCode` | researcher-control code (DES-004 §2 v9) — per-record human label |
| `caption` | free-text caption / notes from the curator |
| `createdAt`, `createdBy`, `updatedAt`, `updatedBy` | audit fields (DES-007) |

**Type-specific additions**:

| Type | Adds |
|---|---|
| `:Image` | `width`, `height`, `colorSpace` (e.g. `sRGB`), legacy `legacyFilename` (kept for forensic traceability — pre-DES-004-v9 it was the only provenance signal) |
| `:Audio` | `durationMs`, `sampleRateHz`, `channels`, `bitrate` |
| `:Video` | `durationMs`, `width`, `height`, `frameRate`, `codec`, `bitrate` |
| `:Model3D` | `format` (`gltf` / `usdz` / `obj` / `fbx` / …), `polyCount`, `hasTextures: Boolean` |

**Derived-asset relationships** (transcoded variants, thumbnails,
LODs) hang off the original via a `:DERIVED_FROM` edge:

```cypher
(original:Media:Video)<-[:DERIVED_FROM {kind: 'POSTER'}]-(poster:Media:Image)
(original:Media:Video)<-[:DERIVED_FROM {kind: 'HLS_PLAYLIST'}]-(playlist:Media:Video)
(original:Media:Image)<-[:DERIVED_FROM {kind: 'RENDITION_THUMB'}]-(thumb:Media:Image)
(original:Media:Audio)<-[:DERIVED_FROM {kind: 'WAVEFORM_PREVIEW'}]-(waveform:Media:Image)
(original:Media:Model3D)<-[:DERIVED_FROM {kind: 'PREVIEW_RENDER'}]-(render:Media:Image)
```

This pattern means:
- Derived assets are first-class `:Media` records with their own
  `mediaId`, `objectKey`, checksum, etc.
- The relationship is type-tagged so consumers know what they're
  pointing at.
- Image renditions (DES-003's THUMB/MEDIUM/LARGE) are now just
  `:Image` records with `:DERIVED_FROM {kind: 'RENDITION_THUMB'}`
  back to the original `:Image`. v1 implementation matches DES-003
  (on-demand generation); the relationship lets us inspect /
  garbage-collect derived assets later.

### Polymorphic catalogue edges

DES-002 currently has `(Specimen)<-[:DEPICTS]-(Image)`. Generalising:

```cypher
(:Specimen)<-[:DEPICTED_IN]-(m:Media)       // image, video, 3D — anything that visually represents the specimen
(:Specimen)<-[:HEARD_IN]-(m:Media:Audio)    // audio recordings of stridulation, courtship, etc.
(:Taxon)<-[:DEPICTED_IN]-(m:Media)          // any media depicting the taxon (not just photos)
(:Locality)<-[:DEPICTED_IN]-(m:Media)       // habitat footage, site photos
```

**Edge name `:DEPICTED_IN` is general** — it accepts any visually-
representational media (image, video, 3D model). `:HEARD_IN` is
audio-specific because the verb is different in domain language.
v1 ships `:DEPICTED_IN` and converts the existing `:DEPICTS` edges
on migration; `:HEARD_IN` is reserved for when audio lands.

### GraphQL schema

```graphql
interface Media implements Node {
  id:          ID!                # "media_<ulid>" (type-prefix uses the umbrella, not the subtype, so resolver dispatch is uniform)
  mediaCode:   String!            # researcher-control code
  mediaType:   MediaType!         # enum mirror of the type label
  mime:        String!
  bytes:       Int!
  caption:     String

  # Polymorphic asset URL — per-type semantics determined by the
  # concrete subtype's implementation of this resolver.
  url:         String!

  # Derived assets — useful generically (clients can list thumbnails /
  # previews without knowing which kind to expect).
  derived(kind: DerivedKind): [Media!]!

  createdAt:   DateTime!
  createdBy:   User
  updatedAt:   DateTime!
  updatedBy:   User
}

enum MediaType { IMAGE AUDIO VIDEO MODEL_3D }

enum DerivedKind {
  RENDITION_THUMB           # image rendition: 250px long side
  RENDITION_MEDIUM          # image rendition: 600px long side
  RENDITION_LARGE           # image rendition: 1000px long side
  POSTER                    # video first-frame poster
  HLS_PLAYLIST              # video HLS variant playlist
  DASH_MANIFEST             # video DASH manifest
  AUDIO_VARIANT             # audio bitrate variant
  WAVEFORM_PREVIEW          # audio waveform image
  PREVIEW_RENDER            # 3D rendered preview image
}

type ImageMedia implements Node & Media {
  id: ID!
  mediaCode: String!
  mediaType: MediaType!
  mime: String!
  bytes: Int!
  caption: String
  derived(kind: DerivedKind): [Media!]!
  createdAt: DateTime!
  createdBy: User
  updatedAt: DateTime!
  updatedBy: User

  # Image-specific fields:
  width:      Int
  height:     Int
  colorSpace: String
  # Image-specific URL resolver: supports size argument for renditions.
  url(size: ImageSize = MEDIUM): String!
}
enum ImageSize { THUMB MEDIUM LARGE ORIGINAL }

type AudioMedia implements Node & Media {
  # ... common interface fields ...
  durationMs:   Int
  sampleRateHz: Int
  channels:     Int
  # Audio-specific URL resolver: supports bitrate variant selection.
  url(bitrate: AudioBitrate = ORIGINAL): String!
}
enum AudioBitrate { ORIGINAL BITRATE_128 BITRATE_64 }

type VideoMedia implements Node & Media {
  # ... common interface fields ...
  durationMs: Int
  width:      Int
  height:     Int
  frameRate:  Float
  codec:      String
  # Video URL resolver: returns the HLS playlist URL (the client follows
  # the playlist to fetch chunks). Falls back to direct MP4 if HLS is
  # not yet generated.
  url(variant: VideoVariant = HLS): String!
}
enum VideoVariant { HLS DASH ORIGINAL }

type Model3DMedia implements Node & Media {
  # ... common interface fields ...
  format:      String     # "gltf", "usdz", "obj", ...
  polyCount:   Int
  hasTextures: Boolean
  # 3D URL resolver: returns the original bundle URL (no variants in v1).
  url: String!
}
```

Polymorphic query example:

```graphql
query SpecimenMedia($id: ID!) {
  specimen(id: $id) {
    specimenCode
    depictedIn {                    # returns [Media!]! — any media depicting this specimen
      __typename
      id
      mediaType
      caption
      url                           # works for all types (each impl decides what it returns)
      ... on ImageMedia {
        width
        height
        derived(kind: RENDITION_THUMB) { id, url }
      }
      ... on VideoMedia {
        durationMs
        derived(kind: POSTER) { url }
      }
      ... on AudioMedia {
        durationMs
        derived(kind: WAVEFORM_PREVIEW) { url }
      }
    }
  }
}
```

In v1 the response only ever contains `ImageMedia` (the only
implemented concrete type), but the query shape clients write today
works without modification when other types arrive.

### REST surface

```
GET    /v1/media/{mediaId}                       # universal — redirects to the original via presigned URL
GET    /v1/media/{mediaId}/derived/{kind}        # universal — redirects to the named derived asset
GET    /v1/media/{mediaId}/{size}                # image-specific (v1 compatibility with DES-003): redirects to the rendition; equivalent to /derived/RENDITION_{SIZE}
GET    /v1/media/{mediaId}/hls                   # video-specific (reserved): returns the HLS playlist
POST   /v1/media                                 # upload; content-type negotiation picks the storage path

(others reserved for type-specific protocol needs)
```

The `/v1/media/{mediaId}` base shape works for any media type. The
`/v1/media/{mediaId}/{size}` legacy path stays so DES-003-era
clients keep working — it's documented as an alias for
`derived/RENDITION_{SIZE}`.

Type-specific paths (`/hls`, `/dash`, `/render-preview`) are
reserved but return `415` until implemented.

### Storage layout

```
s3://bms-media/
├── originals/
│   ├── image/<imageId>.<ext>             # DES-003-compatible layout under image/
│   ├── audio/<audioId>.<ext>             # reserved
│   ├── video/<videoId>.<ext>             # reserved
│   └── model3d/<modelId>/                # reserved — 3D models often have multiple asset files
│       └── <bundleId>/...
└── derived/
    ├── image/<imageId>/<kind>.<ext>      # renditions (e.g. thumb.jpg, medium.jpg)
    ├── video/<videoId>/                  # reserved — HLS / DASH segments + manifest
    │   ├── poster.jpg
    │   ├── hls/master.m3u8
    │   └── hls/<bitrate>/...
    ├── audio/<audioId>/                  # reserved
    │   ├── waveform.png
    │   └── variants/<bitrate>.ogg
    └── model3d/<modelId>/preview.png     # reserved
```

ULID-keyed paths inherit from DES-003 v4. The per-type prefix
(`image/`, `audio/`, ...) keeps storage queries and lifecycle
policies (e.g. cold-storage tier for video originals) cleanly
scoped per type.

`s3://` is MinIO in development and AWS S3 in production; same code
path.

### Upload semantics

`POST /v1/media` accepts multipart uploads. Content-type negotiation
determines the type label:

| Content-Type pattern | Resolved type | Implemented in v1 |
|---|---|---|
| `image/jpeg`, `image/png`, `image/webp` | `:Image` | ✓ |
| `audio/*` | `:Audio` | reserved — returns `415 UNSUPPORTED_MEDIA_TYPE` |
| `video/*` | `:Video` | reserved — returns `415 UNSUPPORTED_MEDIA_TYPE` |
| `model/gltf*`, `model/usdz`, `model/obj`, `application/octet-stream` with `X-Media-Type: MODEL_3D` | `:Model3D` | reserved — returns `415 UNSUPPORTED_MEDIA_TYPE` |
| anything else | — | `415 UNSUPPORTED_MEDIA_TYPE` |

**Per-type size limits** (enforced at upload time):

| Type | v1 limit | Notes |
|---|---|---|
| Image | 25 MB | Inherited from DES-003 (no hard limit documented there; 25 MB is a conservative default) |
| Audio | 100 MB | Reserved; aligns with ~hour-long uncompressed recording |
| Video | 2 GB | Reserved; assumes pre-transcoded 1080p input |
| 3D model | 500 MB | Reserved; structured-light scans run large |

**Per-role limits**: an `EDITOR` can upload up to 100 MB per file
across all types; `ADMIN` can override per-type limits. v1
implements the EDITOR cap on images only.

The upload mutation / endpoint returns the `mediaId` and the
canonical `objectKey` on success. Errors use the §6 envelope.

## Image — concrete v1 implementation

Image is the only concrete type implemented in v1. It carries
every DES-003 v4 decision forward:

- **ULID-keyed S3 paths**: `originals/image/<imageId>.<ext>`.
- **Stable re-runs** of the legacy ETL preserve `imageId` across
  runs (the F2-08 Phase B slice — already shipped).
- **Watermarking out of scope**: backend stores clean canonical
  bytes; per-project branding is client-side (DES-003 v2 decision).
- **Renditions**: THUMB (250px), MEDIUM (600px), LARGE (1000px),
  ORIGINAL (no resize). Generated on-demand on first request,
  cached as `:DERIVED_FROM {kind: RENDITION_THUMB/MEDIUM/LARGE}`
  records.
- **Serving**: presigned-URL redirect, 1 hour TTL.
- **Missing files**: 19 legacy `:Image` records have `bytes = 0,
  checksum = ''` (Phase B Finding #8); resolver returns
  `NOT_FOUND` with `details.reason: 'NO_BYTES_ON_DISK'` rather than
  silently returning a broken URL.

No image behaviour changes from v1 of DES-003. The polymorphism
above is purely additive on top.

## Future types — architectural seats

### Audio

The model and API already accept audio metadata
(`AudioMedia.durationMs`, `sampleRateHz`, etc.) and routing
(`POST /v1/media` with `audio/*` Content-Type). The pieces that
need building before audio can be enabled in v1+:

- **Storage policy** — original files go to `originals/audio/`; no
  transcoding by default. Variants can be added when needed.
- **Waveform preview generation** — a derived `:Image` showing the
  audio amplitude over time. Optional in v1+; nice-to-have for the
  admin UI's audio player widget.
- **No streaming required** — audio files are small enough
  (≤ 100 MB) that presigned-URL direct download works fine.
- **Sample-rate / bitrate metadata** — extracted at upload time via
  `ffprobe` (already required for video if/when that arrives).

Audio is the simplest of the four to implement after image. Most
realistic "second media type" candidate.

### Video

The most complex. Storage + delivery require infrastructure not yet
present:

- **Transcoding worker** — one or more derived assets per upload
  (HLS playlist + segments at multiple bitrates, MP4 fallback, JPEG
  poster). Synchronous transcode at upload-time is too slow for
  curator UX → async worker pool consuming a queue.
- **Streaming protocol** — HLS (Apple-compatible, widest support)
  is the v1 choice if/when video arrives. DASH reserved as a
  variant. Both keyed under `derived/video/<videoId>/`.
- **Player** — UI delivers HLS via `hls.js` or native (`<video>`
  tag on Safari). Backend just serves the manifest + segments via
  presigned URLs.
- **Storage cost** — a 2 GB original + transcoded variants quickly
  exceeds the per-image footprint by 10×. Cold-storage tiering
  (S3 Intelligent-Tiering or explicit lifecycle policy)
  meaningfully affects the bill.

### 3D model

Less infrastructure than video but more format diversity:

- **Format negotiation** — primary v1+ target is glTF (web-friendly,
  open). USDZ for Apple AR previews. OBJ for legacy interoperability.
  FBX considered for completeness.
- **Bundle storage** — many 3D models are multi-file (mesh +
  textures + animations). Bundles stored as a directory under
  `originals/model3d/<modelId>/<bundleId>/`, not a single object.
  The `objectKey` on the `:Model3D` node points at the directory
  marker; `url` resolves to a manifest endpoint that lists the
  bundle's files.
- **Preview generation** — a rendered preview image per model
  (server-side rendering via Blender headless or similar). Heavy;
  could be deferred to the same async worker pool as video.
- **No streaming** — 3D bundles are downloaded whole; the UI
  loads them into Three.js / `<model-viewer>` for display.

## Security considerations

Inherited from DES-003 + DES-007 + DES-004:

- **Bytes are not directly served from a public bucket**; every
  fetch goes through a presigned URL with a TTL the API controls.
- **Upload size + content-type validation** at the API boundary,
  before any bytes hit storage.
- **MIME sniffing**: the declared `Content-Type` is verified
  against the actual bytes (libmagic / `infer` crate) to prevent
  uploading an executable with `Content-Type: image/jpeg`.
- **3D bundle paths** are *not* extracted from user-supplied
  archives in v1 — when 3D arrives, ZIP extraction must use a
  hardened library (no symlinks, path-traversal guard, depth cap).
- **Authorisation**: all media routes respect DES-007's role
  matrix. `GET` is VIEWER+, `POST` is EDITOR+.

## Open Questions

### Open Question 1 — Transcoding worker placement

When video or audio variants need generating, the worker can live:
- (a) **In-process** — same axum binary, separate `tokio` runtime.
  Simple, but ties capacity scaling of the API to transcoding load.
- (b) **Separate worker crate**, same process — `tokio::spawn`'d
  on startup. Clean separation, single deploy.
- (c) **Separate process** — pull jobs from a Postgres / Redis /
  S3-events queue. Scales independently; more operational surface.

(b) is the natural v1+ choice; (c) only when scale demands it.

### Open Question 2 — On-the-fly vs scheduled rendition generation

DES-003 picked on-demand-first-write for image renditions (a cold
thumbnail request blocks the redirect; subsequent requests hit S3).
v1 keeps this. For audio waveforms / video posters / 3D previews,
on-demand may be too slow (a 30-second video poster generation
blocking the redirect would be unacceptable UX).

Likely v1+ policy: image renditions stay on-demand;
audio / video / 3D derived assets are generated at upload time
(synchronously for small ones, queued for large ones).

### Open Question 3 — CDN

Same as DES-003 + DES-004 §11: not in v1; revisit when traffic
warrants. Headers already CDN-friendly.

### Open Question 4 — Captions / subtitles / alt-text

Video subtitles (WebVTT), image alt-text for accessibility, audio
transcripts — all valuable, none in v1. The graph model can carry
these as `:DERIVED_FROM {kind: 'CAPTIONS'}` `:Media` records (or
as plain text properties on the `:Media` node, depending on
volume).

### Open Question 5 — Search inside media metadata

Audio waveform features, image EXIF, video keyframe extraction —
all enable "find videos with X visible" or "find images taken with
Y camera." Not in v1; out-of-band indexing pipelines could feed a
search backend later.

## Build path

EPIC002-F4 slices (under EPIC002 — Backend API):

| Card | Scope |
|---|---|
| `EPIC002-F4-01` | **Polymorphic `:Media` model + REST surface + image concrete type.** Graph migration: rename existing `:Image` nodes to `:Media:Image` (add the umbrella label, no other changes); convert `:DEPICTS` edges to `:DEPICTED_IN`. GraphQL: `Media` interface + `MediaType` enum + `ImageMedia` concrete type + `derived(kind)` resolver. REST: `GET /v1/media/{mediaId}/...` routes; `POST /v1/media` content-type negotiation (image-only in v1, returns `415` for other types). Image-specific routes carry forward from DES-003 unchanged. End-to-end test: upload an image, fetch original + rendition, query via GraphQL polymorphically (`... on ImageMedia { ... }`). |
| `EPIC002-F4-02` | **(Future) First non-image media type.** Most realistic next type is audio — minimal infrastructure (no transcoding required), real curator workflow (stridulation recordings). Lands `AudioMedia` concrete type + waveform-preview generation. Triggers the worker-pool decision (Open Question 1). Not in v1. |
| `EPIC002-F4-03` | **(Future) Video.** The expensive one. Transcoding worker pool, HLS pipeline, poster generation, player UI. Not in v1. |
| `EPIC002-F4-04` | **(Future) 3D models.** glTF / USDZ / OBJ support, bundle storage, preview rendering. Not in v1. |

Only F4-01 is in scope for the first Phase-C delivery. F4-02..04
are listed to clarify what's been *designed for* but not built.

## Related Documents

- [DES-001 — Foundational Architecture](DES-001-foundational-architecture.md)
- [DES-002 — Graph Data Model](DES-002-graph-data-model.md)
  (`:Media` umbrella + per-type labels follow DES-002 principle 7;
  the graph-model additions are captured in
  [DES-002.003 — Polymorphic Media Model](DES-002.003-polymorphic-media.md))
- [DES-003 — Media & File Management](DES-003-media-file-management.md)
  (**superseded by this document**; preserved for audit trail —
  image-specific decisions carried forward verbatim into §"Image"
  here)
- [DES-004 — API Surface Design](DES-004-api-surface-design.md)
  (§13 media-serving conventions; `:Media` follows §2's
  Node + type-prefixed ID + researcher-code conventions)
- [DES-007 — Authentication & Authorization](DES-007-authentication-authorization.md)
  (role-gated uploads; `createdBy` / `updatedBy` audit stamps on
  every `:Media` record)
