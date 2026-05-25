//! Media concern (DES-002 Media ✅ Phase-B scope + DES-003 v3 bytes).
//!
//! Last Phase-B legacy-data slice. Two halves:
//!
//! 1. **Bytes** (DES-003 v3): each legacy image is uploaded to the S3-compatible
//!    bucket `S3_BUCKET` under the **ULID-keyed** path
//!    `originals/<imageId>.<ext>`. We deliberately move away from the legacy
//!    `<md5>.<ext>` filenames at Stage 1 so Stage-2 cutover doesn't have to
//!    rewrite every URL. The legacy filename is still recorded on the node as
//!    `legacyFilename` for forensic traceability.
//!
//!    Re-run idempotency: the `imageId` ULID is **preserved across runs** by
//!    pre-reading the existing `:Image` `(legacyKey → imageId)` map *before*
//!    the DETACH DELETE; the same legacy `_images.id` row therefore lands at
//!    the same `imageId` and the same S3 key on every run, so URLs are stable.
//!
//!    No Rust S3 client deps — disposable ETL shells out to the `aws` CLI
//!    (already required for the dev workflow). Wipes the bucket prefix at the
//!    start to guarantee no orphaned md5-named objects survive the rename.
//!
//! 2. **Graph** (DES-002 Media): `_images` → `:Image` core nodes with
//!    `objectKey`, `mime`, `bytes`, `checksum` (sha256 probed from local
//!    file), `notes`, `legacyFilename`, `legacyKey`, `legacySource`. Edges:
//!    - `(:Image)-[:DEPICTS]->(:Species)` via `_images.SpeciesCode`.
//!    - `(:Image)-[:PHOTOGRAPHED_BY]->(:Person)` via `_images.author_id` →
//!      `_Authors|<id>` (the People slice folded `_Authors` into `:Person`).
//!
//! `(:Image)-[:DEPICTS]->(:Specimen)` is schema-only/ETL-unpopulated (zero
//! legacy specimen images). Editorial metadata deferred (DM-Q9). Width/height
//! deferred (no image-decode dep this phase).

use super::sink::{cypher, Sink};
use super::source::{cell, cell_i64, Source};
use super::users::DATASET_OWNER_USER_ID;
use anyhow::{Context, Result};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use tokio::process::Command;
use ulid::Ulid;

fn env(key: &str, default: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| default.to_string())
}

pub async fn project(src: &Source, neo: &Sink) -> Result<()> {
    ensure_constraints(neo).await?;

    // F0-06: every former `:Image` becomes `:Media:Image` (DES-002.003 /
    // DES-008 polymorphic media). Drop the cross-run ULID-preservation logic
    // since legacyKey is now gone — re-runs assign fresh mediaIds. Pre-
    // cutover this is harmless; post-cutover the curator-facing anchor is
    // `mediaCode`, not the ULID, so URL stability rides on the code instead.
    //
    // Byte processing (width/height/colorSpace extraction + storage-layout
    // shift to `originals/image/<mediaId>.<ext>`) is reserved for the byte
    // re-upload (when legacy files are mounted again); the graph projection
    // itself is now polymorphism-correct.

    // Reset both the umbrella and the type label — DETACH DELETE covers
    // either-or-both depending on which generation last ran.
    neo.run(cypher("MATCH (n) WHERE n:Media OR n:Image DETACH DELETE n"))
        .await?;

    let media_path = env("LEGACY_MEDIA_PATH", "/tmp/linbos-media/images");
    let bucket = env("S3_BUCKET", "bms-media");
    let endpoint = env("S3_ENDPOINT", "http://127.0.0.1:9000");
    // DES-008 storage layout: per-type prefix under originals/.
    let prefix = "originals/image";

    ensure_bucket(&bucket, &endpoint).await?;
    wipe_prefix(&bucket, "originals", &endpoint).await?;

    let mut n_images = 0i64;
    let mut missing_file = 0i64;
    let mut empty_file = 0i64;
    let mut uploaded = 0i64;
    let mut attempted_depicts = 0i64;
    let mut attempted_photo = 0i64;

    for row in src
        .rows("SELECT id, _file, notes, SpeciesCode, author_id FROM `_images`")
        .await?
    {
        let Some(id) = cell_i64(&row, "id") else {
            continue;
        };
        let Some(file_name) = cell(&row, "_file") else {
            empty_file += 1;
            tracing::warn!(image_id = id, "skipping _images row with empty _file");
            continue;
        };

        // Fresh ULID per run (preservation deferred to F0-06b once bytes
        // are mounted again). `mediaCode` deterministic from legacy id so
        // curators have a stable handle even when ULIDs rotate.
        let media_id = Ulid::new().to_string();
        let media_code = format!("image-{id}");
        let ext = extension_of(&file_name);
        let object_key = if ext.is_empty() {
            format!("{prefix}/{media_id}")
        } else {
            format!("{prefix}/{media_id}.{ext}")
        };

        let local_path = Path::new(&media_path).join(&file_name);
        let (bytes, checksum) = match probe_local(&local_path).await {
            Ok(v) => v,
            Err(_) => {
                missing_file += 1;
                tracing::warn!(image_id = id, ?local_path, "image file not on disk");
                (0i64, String::new())
            }
        };

        // Upload only if the local file exists (avoid spurious aws errors).
        if bytes > 0 {
            if let Err(e) = upload_object(&local_path, &bucket, &object_key, &endpoint).await {
                tracing::warn!(image_id = id, ?local_path, error = ?e, "upload failed");
            } else {
                uploaded += 1;
            }
        }

        let mime = mime_from_ext(&file_name);

        neo.run(
            cypher(
                "CREATE (m:Media:Image {
                    mediaId:$mid, mediaCode:$mcode, mediaType:'IMAGE',
                    createdAt:datetime(), createdBy:$by,
                    objectKey:$ok, mime:$mime, bytes:$bytes,
                    checksum:$chk, caption:$caption,
                    legacyFilename:$lf,
                    updatedAt:datetime(), updatedBy:$by
                 })",
            )
            .param("mid", media_id.clone())
            .param("mcode", media_code.clone())
            .param("by", DATASET_OWNER_USER_ID)
            .param("ok", object_key)
            .param("mime", mime)
            .param("bytes", bytes)
            .param("chk", checksum)
            .param("caption", cell(&row, "notes").unwrap_or_default())
            .param("lf", file_name.clone()),
        )
        .await?;
        n_images += 1;

        // DES-008: `:DEPICTS` generalised to `:DEPICTED_IN` (same direction,
        // type-neutral name so video/audio/3D can join the same edge later).
        // Endpoint matched on the new `mediaCode`.
        if let Some(sp) = cell(&row, "SpeciesCode") {
            neo.run(
                cypher(
                    "MATCH (m:Media {mediaCode:$m}) MATCH (s:Species {taxonCode:$s})
                     MERGE (m)-[:DEPICTED_IN]->(s)",
                )
                .param("m", media_code.clone())
                .param("s", sp),
            )
            .await?;
            attempted_depicts += 1;
        }
        if let Some(aid) = cell_i64(&row, "author_id") {
            neo.run(
                cypher(
                    "MATCH (m:Media {mediaCode:$m}) MATCH (p:Person {personCode:$p})
                     MERGE (m)-[:PHOTOGRAPHED_BY]->(p)",
                )
                .param("m", media_code)
                .param("p", format!("author-{aid}")),
            )
            .await?;
            attempted_photo += 1;
        }
    }

    let g_dep = neo
        .scalar_i64(
            "MATCH (:Media)-[r:DEPICTED_IN]->() RETURN count(r) AS c",
            "c",
        )
        .await?;
    let g_pho = neo
        .scalar_i64(
            "MATCH (:Media)-[r:PHOTOGRAPHED_BY]->() RETURN count(r) AS c",
            "c",
        )
        .await?;
    tracing::info!(
        n_images,
        uploaded_to_s3 = uploaded,
        missing_file_on_disk = missing_file,
        empty_file_column = empty_file,
        depicted_in_wired = g_dep,
        depicted_in_dangling = attempted_depicts - g_dep,
        photographed_by_wired = g_pho,
        photographed_by_dangling = attempted_photo - g_pho,
        "projected _images → :Media:Image + edges"
    );

    validate(src, neo).await
}

// --- S3 helpers (shell to aws CLI; no Rust S3 deps) ----------------------

async fn aws_cmd(endpoint: &str) -> Command {
    let mut c = Command::new("aws");
    c.env("AWS_ACCESS_KEY_ID", env("S3_ACCESS_KEY", "minio"))
        .env(
            "AWS_SECRET_ACCESS_KEY",
            env("S3_SECRET_KEY", "miniopassword"),
        )
        .arg("--endpoint-url")
        .arg(endpoint);
    c
}

async fn ensure_bucket(bucket: &str, endpoint: &str) -> Result<()> {
    // Idempotent: `mb` on an existing bucket returns non-zero; ignore.
    let _ = aws_cmd(endpoint)
        .await
        .args(["s3", "mb", &format!("s3://{bucket}")])
        .output()
        .await;
    Ok(())
}

async fn wipe_prefix(bucket: &str, prefix: &str, endpoint: &str) -> Result<()> {
    tracing::info!(
        bucket,
        prefix,
        endpoint,
        "media: wiping S3 prefix for clean ULID re-key"
    );
    let _ = aws_cmd(endpoint)
        .await
        .args([
            "s3",
            "rm",
            &format!("s3://{bucket}/{prefix}/"),
            "--recursive",
            "--quiet",
        ])
        .output()
        .await;
    Ok(())
}

async fn upload_object(local: &Path, bucket: &str, key: &str, endpoint: &str) -> Result<()> {
    let status = aws_cmd(endpoint)
        .await
        .args([
            "s3",
            "cp",
            local.to_string_lossy().as_ref(),
            &format!("s3://{bucket}/{key}"),
            "--only-show-errors",
        ])
        .status()
        .await
        .context("running `aws s3 cp`")?;
    if !status.success() {
        anyhow::bail!("aws s3 cp non-zero ({status}) for {key}");
    }
    Ok(())
}

// --- File probing --------------------------------------------------------

async fn probe_local(path: &PathBuf) -> Result<(i64, String)> {
    let bytes_vec = tokio::fs::read(path).await?;
    let len = bytes_vec.len() as i64;
    let mut hasher = Sha256::new();
    hasher.update(&bytes_vec);
    Ok((len, hex(&hasher.finalize())))
}

fn hex(bytes: &[u8]) -> String {
    const HEX: &[u8] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0xF) as usize] as char);
    }
    out
}

fn extension_of(file_name: &str) -> String {
    file_name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default()
}

fn mime_from_ext(file_name: &str) -> &'static str {
    match extension_of(file_name).as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "tif" | "tiff" => "image/tiff",
        _ => "application/octet-stream",
    }
}

async fn ensure_constraints(neo: &Sink) -> Result<()> {
    // DES-008 / F0-06: constraints live on the `:Media` umbrella so a future
    // `:Audio` / `:Video` / `:Model3D` shares the same id + code namespace.
    for stmt in [
        "CREATE CONSTRAINT media_id IF NOT EXISTS FOR (m:Media) REQUIRE m.mediaId IS UNIQUE",
        "CREATE CONSTRAINT media_code IF NOT EXISTS FOR (m:Media) REQUIRE m.mediaCode IS UNIQUE",
        "CREATE INDEX media_object_key IF NOT EXISTS FOR (m:Media) ON (m.objectKey)",
    ] {
        neo.run(cypher(stmt)).await?;
    }
    Ok(())
}

async fn validate(src: &Source, neo: &Sink) -> Result<()> {
    let src_n = src.count("_images").await?;
    // Subtract empty-`_file` rows skipped by the projection — they don't land
    // as :Media:Image and shouldn't count against the source total.
    let src_empty_file = src
        .scalar_i64("SELECT COUNT(*) FROM `_images` WHERE _file IS NULL OR _file=''")
        .await?;
    let expected = src_n - src_empty_file;
    let g_total = neo
        .scalar_i64("MATCH (m:Media:Image) RETURN count(m) AS c", "c")
        .await?;
    let g_with_bytes = neo
        .scalar_i64(
            "MATCH (m:Media:Image) WHERE m.bytes > 0 RETURN count(m) AS c",
            "c",
        )
        .await?;
    let g_with_checksum = neo
        .scalar_i64(
            "MATCH (m:Media:Image) WHERE m.checksum <> '' RETURN count(m) AS c",
            "c",
        )
        .await?;
    let g_ulid_keys = neo
        .scalar_i64(
            "MATCH (m:Media:Image) WHERE m.objectKey STARTS WITH 'originals/image/' AND m.objectKey CONTAINS m.mediaId RETURN count(m) AS c",
            "c",
        )
        .await?;
    tracing::info!(
        source = src_n,
        expected,
        graph = g_total,
        with_bytes = g_with_bytes,
        with_checksum = g_with_checksum,
        ulid_keyed = g_ulid_keys,
        "image count"
    );
    if g_total != expected {
        anyhow::bail!("media validation FAILED — :Media:Image count != _images-with-_file count");
    }
    if g_ulid_keys != g_total {
        anyhow::bail!("media validation FAILED — some objectKeys don't carry their imageId");
    }
    tracing::info!("media validation: PASS");
    Ok(())
}
