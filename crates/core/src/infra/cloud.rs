//! `CloudProvider` — S3-compatible object storage (MinIO in dev, AWS S3 in
//! prod) behind a small surface: presign a GET, put bytes, get bytes, existence
//! check. Media byte-serving uses presigned-URL redirects (DES-004 §13 /
//! DES-008 §Security), so the API never proxies bytes through itself.

use anyhow::{anyhow, Context, Result};
use s3::creds::Credentials;
use s3::{Bucket, Region};

/// Object-storage connection settings. The `app` crate builds this from its
/// `MediaConfig`; `bms-core` stays free of the figment layer.
pub struct MediaStorageConfig {
    pub bucket: String,
    pub endpoint: String,
    pub region: String,
    pub access_key: String,
    pub secret_key: String,
    /// Path-style addressing (`endpoint/bucket/key`) — required by MinIO.
    pub path_style: bool,
    /// Presigned-URL lifetime in seconds.
    pub presign_ttl_seconds: u32,
}

/// A handle to the media bucket. Cheap to clone at the `Arc` layer the app wraps
/// it in; holds a configured `s3::Bucket` (its own pooled HTTP client).
pub struct CloudProvider {
    bucket: Box<Bucket>,
    presign_ttl_seconds: u32,
}

impl CloudProvider {
    /// Build a provider against the configured bucket/endpoint. Does no network
    /// I/O — the first request establishes a connection.
    pub fn new(cfg: &MediaStorageConfig) -> Result<Self> {
        let region = Region::Custom {
            region: cfg.region.clone(),
            endpoint: cfg.endpoint.clone(),
        };
        let credentials = Credentials::new(
            Some(&cfg.access_key),
            Some(&cfg.secret_key),
            None,
            None,
            None,
        )
        .context("building S3 credentials")?;
        let mut bucket =
            Bucket::new(&cfg.bucket, region, credentials).context("building S3 bucket handle")?;
        if cfg.path_style {
            bucket = bucket.with_path_style();
        }
        Ok(Self {
            bucket,
            presign_ttl_seconds: cfg.presign_ttl_seconds,
        })
    }

    /// A presigned GET URL for `object_key`, valid for the configured TTL. The
    /// URL carries its own auth, so it works in an `<img>` tag without a bearer.
    pub async fn presign_get(&self, object_key: &str) -> Result<String> {
        self.bucket
            .presign_get(object_key, self.presign_ttl_seconds, None)
            .await
            .context("presigning media GET")
    }

    /// Upload bytes under `object_key` with an explicit content type.
    pub async fn put(&self, object_key: &str, bytes: &[u8], content_type: &str) -> Result<()> {
        let resp = self
            .bucket
            .put_object_with_content_type(object_key, bytes, content_type)
            .await
            .context("uploading media object")?;
        let code = resp.status_code();
        if !(200..300).contains(&code) {
            return Err(anyhow!("S3 put returned status {code}"));
        }
        Ok(())
    }

    /// Fetch the bytes at `object_key`; `Ok(None)` if the object is absent (404).
    pub async fn get(&self, object_key: &str) -> Result<Option<Vec<u8>>> {
        let resp = self
            .bucket
            .get_object(object_key)
            .await
            .context("fetching media object")?;
        match resp.status_code() {
            200 => Ok(Some(resp.to_vec())),
            404 => Ok(None),
            code => Err(anyhow!("S3 get returned status {code}")),
        }
    }

    /// True if an object exists at `object_key` (used to skip regenerating a
    /// cached rendition).
    pub async fn exists(&self, object_key: &str) -> Result<bool> {
        let (_head, code) = self
            .bucket
            .head_object(object_key)
            .await
            .context("heading media object")?;
        Ok(code == 200)
    }
}
