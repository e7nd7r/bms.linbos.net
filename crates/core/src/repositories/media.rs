//! `:Media` read + write repository (DES-008). Fetch-by-id, the batch loader
//! for taxon depictions (`(:Taxon)<-[:DEPICTED_IN]-(:Media)`), the derived-asset
//! query (`:DERIVED_FROM`), and the image-upload create.
//!
//! Only the `:Image` concrete type is written in v1; reads are polymorphic over
//! the `:Media` umbrella so other types drop in without a repository change.

use std::collections::HashMap;

use anyhow::{Context as _, Result};
use neo4rs::{query, Graph, Row};

use crate::domain::media::{Media, MediaType};

/// Shared projection of a `:Media` node, bound to alias `m`.
pub(crate) const RETURN_MEDIA: &str = "RETURN m.mediaId AS mediaId, \
     coalesce(m.mediaCode, m.mediaId) AS mediaCode, m.mediaType AS mediaType, \
     m.mime AS mime, coalesce(m.bytes, 0) AS bytes, m.checksum AS checksum, \
     m.objectKey AS objectKey, m.caption AS caption, m.width AS width, \
     m.height AS height, m.colorSpace AS colorSpace";

/// Fields needed to create an `:Image` on upload. Bytes are already in storage
/// under `object_key` (which embeds `media_id`); this records the graph node.
pub struct NewImage<'a> {
    pub media_id: &'a str,
    pub media_code: &'a str,
    pub mime: &'a str,
    pub bytes: i64,
    pub checksum: &'a str,
    pub object_key: &'a str,
    pub caption: Option<&'a str>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub color_space: Option<&'a str>,
}

pub struct MediaRepo<'a> {
    graph: &'a Graph,
}

impl<'a> MediaRepo<'a> {
    pub fn new(graph: &'a Graph) -> Self {
        Self { graph }
    }

    pub async fn find_by_id(&self, media_id: &str) -> Result<Option<Media>> {
        let cypher = format!("MATCH (m:Media {{mediaId: $id}}) {RETURN_MEDIA}");
        let mut stream = self
            .graph
            .execute(query(&cypher).param("id", media_id))
            .await?;
        Ok(match stream.next().await? {
            Some(row) => Some(row_to_media(&row)?),
            None => None,
        })
    }

    /// Batch-load the media depicting each taxon
    /// (`(:Taxon)<-[:DEPICTED_IN]-(:Media)`), grouped by `taxonId`.
    pub async fn media_by_taxon_ids(
        &self,
        taxon_ids: &[String],
    ) -> Result<HashMap<String, Vec<Media>>> {
        let cypher = "MATCH (t:Taxon)<-[:DEPICTED_IN]-(m:Media) WHERE t.taxonId IN $ids \
             RETURN t.taxonId AS sourceId, m.mediaId AS mediaId, \
                    coalesce(m.mediaCode, m.mediaId) AS mediaCode, m.mediaType AS mediaType, \
                    m.mime AS mime, coalesce(m.bytes, 0) AS bytes, m.checksum AS checksum, \
                    m.objectKey AS objectKey, m.caption AS caption, m.width AS width, \
                    m.height AS height, m.colorSpace AS colorSpace \
             ORDER BY m.mediaCode ASC, m.mediaId ASC";
        let mut stream = self
            .graph
            .execute(query(cypher).param("ids", taxon_ids))
            .await?;
        let mut out: HashMap<String, Vec<Media>> = HashMap::new();
        while let Some(row) = stream.next().await? {
            let source_id: String = row.get("sourceId")?;
            out.entry(source_id).or_default().push(row_to_media(&row)?);
        }
        Ok(out)
    }

    /// The derived assets of a media record, optionally filtered to one `kind`
    /// (`(original)<-[:DERIVED_FROM {kind}]-(derived:Media)`). Empty in v1 —
    /// image renditions are cached in object storage by deterministic key, not
    /// yet recorded as graph nodes (DES-008 defers the `:DERIVED_FROM` records).
    pub async fn derived(&self, media_id: &str, kind: Option<&str>) -> Result<Vec<Media>> {
        let rel = if kind.is_some() {
            "-[:DERIVED_FROM {kind: $kind}]-"
        } else {
            "-[:DERIVED_FROM]-"
        };
        let cypher = format!("MATCH (:Media {{mediaId: $id}})<{rel}(m:Media) {RETURN_MEDIA}");
        let mut stream = self
            .graph
            .execute(query(&cypher).param("id", media_id).param("kind", kind))
            .await?;
        let mut out = Vec::new();
        while let Some(row) = stream.next().await? {
            out.push(row_to_media(&row)?);
        }
        Ok(out)
    }

    /// Create an `:Media:Image` node for a freshly-uploaded image. Bytes are
    /// already stored under `object_key`; this records the catalogue node,
    /// audit-stamped to `caller`.
    pub async fn create_image(&self, new: NewImage<'_>, caller: &str) -> Result<Media> {
        let cypher = format!(
            "CREATE (m:Media:Image {{mediaId: $id, mediaCode: $code, mediaType: 'IMAGE', \
                 mime: $mime, bytes: $bytes, checksum: $checksum, objectKey: $ok, \
                 caption: $caption, width: $width, height: $height, colorSpace: $colorSpace, \
                 createdAt: datetime(), createdBy: $by, updatedAt: datetime(), updatedBy: $by}}) \
             {RETURN_MEDIA}"
        );
        let mut stream = self
            .graph
            .execute(
                query(&cypher)
                    .param("id", new.media_id)
                    .param("code", new.media_code)
                    .param("mime", new.mime)
                    .param("bytes", new.bytes)
                    .param("checksum", new.checksum)
                    .param("ok", new.object_key)
                    .param("caption", new.caption)
                    .param("width", new.width)
                    .param("height", new.height)
                    .param("colorSpace", new.color_space)
                    .param("by", caller),
            )
            .await?;
        match stream.next().await? {
            Some(row) => row_to_media(&row),
            None => Err(anyhow::anyhow!("media vanished immediately after CREATE")),
        }
    }

    /// Link a media record to the taxon it depicts
    /// (`(:Media)-[:DEPICTED_IN]->(:Taxon)`). Returns `false` if either node is
    /// missing (nothing linked).
    pub async fn link_depicted_taxon(&self, media_id: &str, taxon_id: &str) -> Result<bool> {
        let cypher = "MATCH (m:Media {mediaId: $mid}) MATCH (t:Taxon {taxonId: $tid}) \
             MERGE (m)-[:DEPICTED_IN]->(t) RETURN count(*) AS linked";
        let mut stream = self
            .graph
            .execute(query(cypher).param("mid", media_id).param("tid", taxon_id))
            .await?;
        Ok(match stream.next().await? {
            Some(row) => row.get::<i64>("linked")? > 0,
            None => false,
        })
    }
}

/// Map a `RETURN_MEDIA` row (or a join projecting the same aliases) to [`Media`].
pub(crate) fn row_to_media(row: &Row) -> Result<Media> {
    let media_type_s: String = row.get("mediaType")?;
    Ok(Media {
        media_id: row.get("mediaId")?,
        media_code: row.get("mediaCode")?,
        media_type: MediaType::from_stored(&media_type_s)
            .with_context(|| format!("unknown stored mediaType {media_type_s:?}"))?,
        mime: row.get("mime")?,
        bytes: row.get("bytes")?,
        checksum: row.get("checksum")?,
        object_key: row.get("objectKey")?,
        caption: row.get("caption")?,
        width: row.get("width")?,
        height: row.get("height")?,
        color_space: row.get("colorSpace")?,
    })
}
