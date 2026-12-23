//! Rebuild one derived proof index. Never open the live door's scratch directory.
use mjolnir_blob_door::{hash_from_base58, proof, s3::S3Canonical, DiskCache, DEFAULT_MAX_BYTES};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut args = std::env::args().skip(1);
    let root = args
        .next()
        .filter(|s| s.len() <= 44)
        .and_then(|s| hash_from_base58(&s))
        .filter(|_| args.next().is_none())
        .ok_or("usage: mjolnir-blob-repair <base58-root>")?;
    let max = match std::env::var("BLOB_DOOR_MAX_BYTES") {
        Ok(value) => value.parse()?,
        Err(std::env::VarError::NotPresent) => DEFAULT_MAX_BYTES,
        Err(e) => return Err(e.into()),
    };
    let dir = tempfile::tempdir()?;
    let scratch = DiskCache::open(dir.path().to_owned(), 0).await?;
    let store = S3Canonical::from_env().await?;
    proof::repair(&store, &scratch, root, max).await?;
    Ok(())
}
