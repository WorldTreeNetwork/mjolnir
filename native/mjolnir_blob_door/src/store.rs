use std::path::Path;
use std::pin::Pin;

use async_trait::async_trait;
use bytes::Bytes;
use futures_util::Stream;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("origin length differs from the pinned length")]
    LengthMismatch,
    #[error("not found")]
    NotFound,
    #[error("backend: {0}")]
    Backend(String),
}

pub type BlobStream = Pin<Box<dyn Stream<Item = Result<Bytes, std::io::Error>> + Send>>;

#[async_trait]
pub trait CanonicalStore: Send + Sync {
    async fn get(&self, key: &str) -> Result<Vec<u8>, StoreError>;
    async fn get_stream(&self, key: &str) -> Result<(u64, BlobStream), StoreError>;
    async fn head(&self, key: &str) -> Result<u64, StoreError>;
    async fn put(&self, key: &str, bytes: Vec<u8>) -> Result<(), StoreError>;
    async fn put_path(&self, key: &str, path: &Path) -> Result<(), StoreError>;
}

pub fn object_key(hash_b58: &str) -> String {
    format!("blob/b3/{hash_b58}")
}

pub fn outboard_key(hash_b58: &str) -> String {
    format!("blob/b3/{hash_b58}.obao")
}

/// Gateway readers have no authority to ingest or access caller-selected keys.
#[async_trait]
pub trait RangeSource: Send + Sync + 'static {
    async fn read_blob(
        &self,
        root: &[u8; 32],
        object_len: u64,
        range: std::ops::Range<u64>,
    ) -> Result<BlobStream, StoreError>;
    async fn read_raw(
        &self,
        root: &[u8; 32],
        object_len: u64,
        range: std::ops::Range<u64>,
    ) -> Result<BlobStream, StoreError>;
    async fn read_index(
        &self,
        root: &[u8; 32],
        object_len: u64,
        range: std::ops::Range<u64>,
    ) -> Result<BlobStream, StoreError>;
}

#[async_trait]
impl RangeSource for S3RangeReader {
    async fn read_blob(
        &self,
        root: &[u8; 32],
        object_len: u64,
        range: std::ops::Range<u64>,
    ) -> Result<BlobStream, StoreError> {
        S3RangeReader::read_blob(self, root, object_len, range).await
    }
    async fn read_raw(
        &self,
        root: &[u8; 32],
        object_len: u64,
        range: std::ops::Range<u64>,
    ) -> Result<BlobStream, StoreError> {
        // The raw endpoint streams even a full representation in one request.
        self.read_span(
            object_key(&crate::hash_to_base58(root)),
            object_len,
            range,
            object_len,
        )
        .await
    }
    async fn read_index(
        &self,
        root: &[u8; 32],
        object_len: u64,
        range: std::ops::Range<u64>,
    ) -> Result<BlobStream, StoreError> {
        S3RangeReader::read_index(self, root, object_len, range).await
    }
}

/// Range-only access to canonical storage. The caller pins the object length
/// and is responsible for authorization, integrity checks, and any retries.
/// Poll the returned stream through EOF to confirm the body completed. Dropping
/// the stream cancels the read.
pub struct S3RangeReader {
    client: aws_sdk_s3::Client,
    bucket: String,
}

impl S3RangeReader {
    pub fn new(client: aws_sdk_s3::Client, bucket: impl Into<String>) -> Self {
        Self {
            client,
            bucket: bucket.into(),
        }
    }

    /// Read a nonempty half-open span of at most 16 MiB from the blob.
    pub async fn read_blob(
        &self,
        root: &[u8; 32],
        object_len: u64,
        range: std::ops::Range<u64>,
    ) -> Result<BlobStream, StoreError> {
        self.read_span(
            object_key(&crate::hash_to_base58(root)),
            object_len,
            range,
            16 * 1024 * 1024,
        )
        .await
    }

    /// Read a nonempty half-open span of at most 256 KiB from the protected
    /// index. Its total length is derived from the pinned blob length.
    pub async fn read_index(
        &self,
        root: &[u8; 32],
        object_len: u64,
        range: std::ops::Range<u64>,
    ) -> Result<BlobStream, StoreError> {
        let index_len = object_len.div_ceil(crate::proof::GROUP).saturating_sub(1) * 64;
        self.read_span(crate::proof::index_key(root), index_len, range, 256 * 1024)
            .await
    }

    async fn read_span(
        &self,
        key: String,
        total: u64,
        range: std::ops::Range<u64>,
        limit: u64,
    ) -> Result<BlobStream, StoreError> {
        self.read_version_span(key, None, total, range, limit).await
    }

    /// Managed readers supply a journal-pinned physical key and version.
    pub async fn read_version_span(
        &self,
        key: String,
        version: Option<&str>,
        total: u64,
        range: std::ops::Range<u64>,
        limit: u64,
    ) -> Result<BlobStream, StoreError> {
        let len = range
            .end
            .checked_sub(range.start)
            .filter(|len| *len != 0 && *len <= limit && range.end <= total)
            .ok_or_else(|| StoreError::Backend("invalid storage range".into()))?;
        let start = range.start;
        let last = range.end - 1;
        let output = self
            .client
            .get_object()
            .bucket(&self.bucket)
            .key(key)
            .set_version_id(version.map(str::to_owned))
            .range(format!("bytes={start}-{last}"))
            .customize()
            .interceptor(ExpectPartial {
                len,
                content_range: format!("bytes {start}-{last}/{total}"),
            })
            .config_override(
                aws_sdk_s3::Config::builder()
                    .retry_config(aws_sdk_s3::config::retry::RetryConfig::disabled()),
            )
            .send()
            .await
            .map_err(|err| {
                if let Some(response) = err.raw_response() {
                    let expected = match response.status().as_u16() {
                        404 => return StoreError::NotFound,
                        206 => Some(format!("bytes {start}-{last}")),
                        416 => Some("bytes *".to_owned()),
                        _ => None,
                    };
                    let mut values = response.headers().get_all("content-range");
                    if let (Some(expected), Some(value), None) =
                        (expected, values.next(), values.next())
                    {
                        if let Some((span, size)) = value.rsplit_once('/') {
                            if span.eq_ignore_ascii_case(&expected)
                                && size.bytes().all(|b| b.is_ascii_digit())
                                && size.parse::<u64>().is_ok_and(|n| n != total)
                            {
                                return StoreError::LengthMismatch;
                            }
                        }
                    }
                }
                let details = aws_sdk_s3::error::DisplayErrorContext(&err);
                StoreError::Backend(format!("storage range GET: {details}"))
            })?;
        if version.is_some() && output.version_id() != version {
            return Err(StoreError::Backend("unexpected storage version".into()));
        }
        Ok(exact_body(
            tokio_util::io::ReaderStream::with_capacity(output.body.into_async_read(), 64 * 1024),
            len,
        ))
    }
}

#[derive(Debug)]
struct ExpectPartial {
    len: u64,
    content_range: String,
}

impl aws_sdk_s3::config::Intercept for ExpectPartial {
    fn name(&self) -> &'static str {
        "ExpectPartial"
    }

    fn read_before_deserialization(
        &self,
        context: &aws_sdk_s3::config::interceptors::BeforeDeserializationInterceptorContextRef<'_>,
        _: &aws_sdk_s3::config::RuntimeComponents,
        _: &mut aws_sdk_s3::config::ConfigBag,
    ) -> Result<(), aws_sdk_s3::error::BoxError> {
        let response = context.response();
        if response.status().as_u16() != 206 {
            return Err(format!("unexpected storage range status {}", response.status()).into());
        }

        let headers = response.headers();
        let mut ranges = headers.get_all("content-range");
        let mut lengths = headers.get_all("content-length");
        let mut encodings = headers.get_all("content-encoding");
        if !ranges
            .next()
            .is_some_and(|range| range.eq_ignore_ascii_case(&self.content_range))
            || ranges.next().is_some()
            || lengths
                .next()
                .filter(|len| len.bytes().all(|byte| byte.is_ascii_digit()))
                .and_then(|len| len.parse::<u64>().ok())
                != Some(self.len)
            || lengths.next().is_some()
            || headers.get("transfer-encoding").is_some()
            || encodings
                .next()
                .is_some_and(|coding| !coding.eq_ignore_ascii_case("identity"))
            || encodings.next().is_some()
        {
            return Err("unexpected storage range response headers".into());
        }
        Ok(())
    }
}

fn exact_body(
    mut body: impl Stream<Item = Result<Bytes, std::io::Error>> + Send + Unpin + 'static,
    mut remaining: u64,
) -> BlobStream {
    use futures_util::StreamExt;
    use std::io::{Error, ErrorKind};

    Box::pin(async_stream::try_stream! {
        while let Some(chunk) = body.next().await {
            let bytes = chunk?;
            remaining = remaining.checked_sub(bytes.len() as u64)
                .ok_or_else(|| Error::new(ErrorKind::InvalidData, "storage range body too long"))?;
            yield bytes;
        }
        if remaining != 0 {
            Err(Error::new(ErrorKind::UnexpectedEof, "storage range body truncated"))?;
        }
    })
}

#[cfg(test)]
mod storage_range_tests {
    use super::exact_body;
    use bytes::Bytes;
    use futures_util::{stream, StreamExt};

    #[tokio::test]
    async fn overlong_chunk_is_never_yielded() {
        let source = stream::iter([Ok(Bytes::from_static(b"a")), Ok(Bytes::from_static(b"bc"))]);
        let mut body = exact_body(source, 2);
        assert_eq!(body.next().await.unwrap().unwrap(), &b"a"[..]);
        assert_eq!(
            body.next().await.unwrap().unwrap_err().kind(),
            std::io::ErrorKind::InvalidData,
        );
        assert!(body.next().await.is_none());
    }
}
