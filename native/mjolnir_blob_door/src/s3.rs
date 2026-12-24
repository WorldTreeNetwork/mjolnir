use std::path::Path;

use async_trait::async_trait;
use aws_sdk_s3::config::{BehaviorVersion, Credentials, Region};
use aws_sdk_s3::primitives::ByteStream;
use aws_sdk_s3::types::{CompletedMultipartUpload, CompletedPart};
use aws_sdk_s3::Client;
use futures_util::StreamExt;
use tokio_util::io::ReaderStream;

use crate::store::{BlobStream, CanonicalStore, StoreError};

/// Below this, a single PutObject. B2/S3 single-PUT max is 5 GiB;
/// 64 MiB is well under and matches the old RAM cap as the pump unit.
pub const MULTIPART_THRESHOLD: u64 = 64 * 1024 * 1024;
const MIN_PART: u64 = 16 * 1024 * 1024;
const MAX_PARTS: u64 = 10_000;

pub struct S3Canonical {
    client: Client,
    bucket: String,
}

impl S3Canonical {
    /// Hand the read gateway a narrow interface without exposing the SDK client.
    pub fn ranges(&self) -> crate::store::S3RangeReader {
        crate::store::S3RangeReader::new(self.client.clone(), self.bucket.clone())
    }

    pub async fn from_env() -> Result<Self, StoreError> {
        let endpoint = required("B2_ENDPOINT")?;
        let region = std::env::var("B2_REGION").unwrap_or_else(|_| "us-west-004".into());
        let bucket = required("B2_BUCKET")?;
        let key_id = required("B2_KEY_ID")?;
        let app_key = required("B2_APPLICATION_KEY")?;

        let creds = Credentials::new(key_id, app_key, None, None, "blob-door");
        let config = aws_sdk_s3::Config::builder()
            .endpoint_url(endpoint)
            .region(Region::new(region))
            .credentials_provider(creds)
            .force_path_style(true)
            .behavior_version(BehaviorVersion::latest())
            .build();

        Ok(Self {
            client: Client::from_conf(config),
            bucket,
        })
    }

    /// Not on the HTTP surface. Tests delete objects they created.
    pub async fn delete_object(&self, key: &str) -> Result<(), StoreError> {
        self.client
            .delete_object()
            .bucket(&self.bucket)
            .key(key)
            .send()
            .await
            .map_err(|e| StoreError::Backend(e.to_string()))?;
        Ok(())
    }

    async fn put_simple(&self, key: &str, path: &Path, len: u64) -> Result<(), StoreError> {
        let body = ByteStream::from_path(path)
            .await
            .map_err(|e| StoreError::Backend(e.to_string()))?;
        self.client
            .put_object()
            .bucket(&self.bucket)
            .key(key)
            .content_length(len as i64)
            .body(body)
            .send()
            .await
            .map_err(|e| StoreError::Backend(e.to_string()))?;
        Ok(())
    }

    /// Stream an anonymous, hash-checked spool using an explicitly supplied
    /// managed-bucket client. Never consult legacy credentials or cache paths.
    pub async fn put_spooled_multipart(
        client: Client,
        bucket: String,
        key: &str,
        file: tokio::fs::File,
        len: u64,
    ) -> Result<(), StoreError> {
        if len == 0
            || len > crate::DEFAULT_MAX_BYTES
            || file
                .metadata()
                .await
                .map_err(|e| StoreError::Backend(e.to_string()))?
                .len()
                != len
        {
            return Err(StoreError::LengthMismatch);
        }
        Self { client, bucket }
            .put_multipart(key, PartSource::Spool(file), len, true)
            .await
            .map(|_| ())
    }

    /// Only for fresh, random managed upload names. Never target a logical key.
    pub async fn put_versioned_spool(
        client: Client,
        bucket: String,
        key: &str,
        file: tokio::fs::File,
        len: u64,
    ) -> Result<String, StoreError> {
        if !key.starts_with("managed/uploads/v1/")
            || len == 0
            || len > crate::DEFAULT_MAX_BYTES
            || file
                .metadata()
                .await
                .map_err(|e| StoreError::Backend(e.to_string()))?
                .len()
                != len
        {
            return Err(StoreError::LengthMismatch);
        }
        Self { client, bucket }
            .put_multipart(key, PartSource::Spool(file), len, false)
            .await?
            .filter(|v| !v.is_empty() && v != "null")
            .ok_or_else(|| StoreError::Backend("missing upload version".into()))
    }

    async fn put_multipart(
        &self,
        key: &str,
        source: PartSource<'_>,
        len: u64,
        conditional: bool,
    ) -> Result<Option<String>, StoreError> {
        let part_size = part_size_for(len);
        let created = self
            .client
            .create_multipart_upload()
            .bucket(&self.bucket)
            .key(key)
            .send()
            .await
            .map_err(|e| StoreError::Backend(e.to_string()))?;
        let upload_id = created
            .upload_id()
            .ok_or_else(|| StoreError::Backend("multipart upload id missing".into()))?
            .to_string();

        let mut cleanup = MultipartCleanup(Some(
            self.client
                .abort_multipart_upload()
                .bucket(&self.bucket)
                .key(key)
                .upload_id(&upload_id),
        ));
        let mut offset = 0u64;
        let mut part_number = 1i32;
        let mut parts: Vec<CompletedPart> = Vec::new();

        while offset < len {
            let this = (len - offset).min(part_size);
            let body = source.part(offset, this).await?;
            let resp = self
                .client
                .upload_part()
                .bucket(&self.bucket)
                .key(key)
                .upload_id(&upload_id)
                .part_number(part_number)
                .content_length(this as i64)
                .body(body)
                .send()
                .await
                .map_err(|e| StoreError::Backend(e.to_string()))?;
            let etag = resp
                .e_tag()
                .ok_or_else(|| StoreError::Backend("part etag missing".into()))?
                .to_string();
            parts.push(
                CompletedPart::builder()
                    .part_number(part_number)
                    .e_tag(etag)
                    .build(),
            );
            offset += this;
            part_number += 1;
        }

        let result = self
            .client
            .complete_multipart_upload()
            .set_if_none_match(conditional.then(|| "*".to_owned()))
            .bucket(&self.bucket)
            .key(key)
            .upload_id(&upload_id)
            .multipart_upload(
                CompletedMultipartUpload::builder()
                    .set_parts(Some(parts))
                    .build(),
            )
            .send()
            .await
            .map_err(|e| StoreError::Backend(e.to_string()))?;
        cleanup.0.take();
        Ok(result.version_id().map(str::to_owned))
    }
}

// On cancellation the failed upload must not keep a whole part in memory.
// Abort is best effort. Bucket lifecycle cleanup still covers process death.
struct MultipartCleanup(
    Option<
        aws_sdk_s3::operation::abort_multipart_upload::builders::AbortMultipartUploadFluentBuilder,
    >,
);

impl Drop for MultipartCleanup {
    fn drop(&mut self) {
        if let (Some(request), Ok(runtime)) = (self.0.take(), tokio::runtime::Handle::try_current())
        {
            runtime.spawn(async move {
                if !matches!(
                    tokio::time::timeout(std::time::Duration::from_secs(30), request.send()).await,
                    Ok(Ok(_))
                ) {
                    tracing::warn!("multipart cleanup could not be confirmed");
                }
            });
        }
    }
}

enum PartSource<'a> {
    Path(&'a Path),
    Spool(tokio::fs::File),
}

impl PartSource<'_> {
    async fn part(&self, offset: u64, length: u64) -> Result<ByteStream, StoreError> {
        let builder = ByteStream::read_from()
            .offset(offset)
            .length(aws_sdk_s3::primitives::Length::Exact(length))
            .buffer_size(64 * 1024);
        let builder = match self {
            Self::Path(path) => builder.path(path),
            Self::Spool(file) => {
                // Duplicated descriptors share a cursor. Consume parts serially.
                let mut part = file
                    .try_clone()
                    .await
                    .map_err(|e| StoreError::Backend(e.to_string()))?;
                if offset == 0 {
                    use tokio::io::AsyncSeekExt;
                    part.rewind()
                        .await
                        .map_err(|e| StoreError::Backend(e.to_string()))?;
                }
                builder.file(part)
            }
        };
        builder
            .build()
            .await
            .map_err(|e| StoreError::Backend(e.to_string()))
    }
}

fn part_size_for(len: u64) -> u64 {
    let needed = len.div_ceil(MAX_PARTS).max(1);
    needed.max(MIN_PART)
}

fn required(name: &str) -> Result<String, StoreError> {
    std::env::var(name)
        .ok()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| StoreError::Backend(format!("{name} is required")))
}

#[async_trait]
impl CanonicalStore for S3Canonical {
    async fn get(&self, key: &str) -> Result<Vec<u8>, StoreError> {
        let (len, mut stream) = self.get_stream(key).await?;
        let mut out = Vec::with_capacity(len.min(64 * 1024 * 1024) as usize);
        while let Some(chunk) = stream.next().await {
            let bytes = chunk.map_err(|e| StoreError::Backend(e.to_string()))?;
            out.extend_from_slice(&bytes);
        }
        Ok(out)
    }

    async fn get_stream(&self, key: &str) -> Result<(u64, BlobStream), StoreError> {
        let out = self
            .client
            .get_object()
            .bucket(&self.bucket)
            .key(key)
            .send()
            .await
            .map_err(|e| {
                classify_missing(e.as_service_error().map(|se| se.is_no_such_key()), &e)
            })?;
        let len = out.content_length().unwrap_or(0) as u64;
        let reader = out.body.into_async_read();
        let stream = ReaderStream::new(reader);
        Ok((len, Box::pin(stream)))
    }

    async fn head(&self, key: &str) -> Result<u64, StoreError> {
        let out = self
            .client
            .head_object()
            .bucket(&self.bucket)
            .key(key)
            .send()
            .await
            .map_err(|e| classify_missing(e.as_service_error().map(|se| se.is_not_found()), &e))?;
        Ok(out.content_length().unwrap_or(0) as u64)
    }

    async fn put(&self, key: &str, bytes: Vec<u8>) -> Result<(), StoreError> {
        let len = bytes.len() as u64;
        self.client
            .put_object()
            .bucket(&self.bucket)
            .key(key)
            .content_length(len as i64)
            .body(ByteStream::from(bytes))
            .send()
            .await
            .map_err(|e| StoreError::Backend(e.to_string()))?;
        Ok(())
    }

    async fn put_path(&self, key: &str, path: &Path) -> Result<(), StoreError> {
        let len = tokio::fs::metadata(path)
            .await
            .map_err(|e| StoreError::Backend(e.to_string()))?
            .len();
        if len <= MULTIPART_THRESHOLD {
            self.put_simple(key, path, len).await
        } else {
            self.put_multipart(key, PartSource::Path(path), len, false)
                .await
                .map(|_| ())
        }
    }
}

fn classify_missing(typed: Option<bool>, err: &impl std::fmt::Debug) -> StoreError {
    if typed == Some(true) {
        return StoreError::NotFound;
    }
    let debug = format!("{err:?}");
    if debug.contains("404") || debug.contains("NoSuchKey") || debug.contains("NotFound") {
        StoreError::NotFound
    } else {
        StoreError::Backend(debug)
    }
}

#[cfg(test)]
mod part_size_tests {
    #[tokio::test]
    async fn anonymous_spool_parts_seek_and_rewind() {
        use std::io::Write;
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(b"abcdefghij").unwrap();
        let source = super::PartSource::Spool(tokio::fs::File::from_std(file));
        for (offset, expected) in [(0, "abc"), (3, "def"), (6, "ghi"), (0, "abc")] {
            let body = source
                .part(offset, 3)
                .await
                .unwrap()
                .collect()
                .await
                .unwrap()
                .into_bytes();
            assert_eq!(&body[..], expected.as_bytes());
        }
        assert!(source.part(9, 2).await.is_err());
    }

    #[tokio::test]
    async fn file_parts_are_bounded_and_exact() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let data: Vec<_> = (0..300_000).map(|n| (n % 251) as u8).collect();
        std::fs::write(file.path(), &data).unwrap();
        let mut part = super::PartSource::Path(file.path())
            .part(555, 170_000)
            .await
            .unwrap();
        let mut bytes = Vec::new();
        while let Some(chunk) = part.next().await {
            let chunk = chunk.unwrap();
            assert!(chunk.len() <= 64 * 1024);
            bytes.extend_from_slice(&chunk);
        }
        assert_eq!(bytes, &data[555..170_555]);
        assert!(super::PartSource::Path(file.path())
            .part(299_999, 2)
            .await
            .is_err());
    }

    use super::{part_size_for, MAX_PARTS, MIN_PART, MULTIPART_THRESHOLD};

    #[test]
    fn small_object_uses_min_part() {
        assert_eq!(part_size_for(1), MIN_PART);
        assert_eq!(part_size_for(MULTIPART_THRESHOLD), MIN_PART);
    }

    #[test]
    fn tib_stays_under_max_parts() {
        let tib = 1u64 << 40;
        let part = part_size_for(tib);
        let parts = tib.div_ceil(part);
        assert!(parts <= MAX_PARTS, "parts={parts} part={part}");
        assert!(part >= MIN_PART);
    }
}
