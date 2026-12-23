// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 World Tree Network Foundation and the Mjolnir contributors

use serde_json::{json, Value};

use super::*;

#[derive(Clone)]
pub struct EdgeboxAliases {
    namespace: NamespaceId,
    name: PublicationName,
    origin: String,
}

impl EdgeboxAliases {
    /// The public origin is configured by the host, independently of Host and
    /// forwarding headers. It must be an HTTPS origin without user information.
    pub fn new(namespace: NamespaceId, name: PublicationName, origin: Uri) -> Option<Self> {
        let authority = origin.authority()?;
        if origin.scheme_str() != Some("https")
            || authority.as_str().contains('@')
            || authority.host().is_empty()
            || origin.path() != "/"
            || origin.query().is_some()
        {
            return None;
        }
        Some(Self {
            namespace,
            name,
            origin: format!("https://{authority}"),
        })
    }
}

const LATEST: &str = "/edgebox/latest";
const IMAGE: &str = "/edgebox/latest.img.xz";
const CHECKSUM: &str = "/edgebox/latest.sha256";
const MANIFEST: &str = "/edgebox/latest.manifest";

pub(super) fn routes(router: Router<PublicRead>) -> Router<PublicRead> {
    router
        .route(LATEST, get(latest))
        .route(IMAGE, get(latest))
        .route(CHECKSUM, get(latest))
        .route(MANIFEST, get(latest))
}

async fn latest(State(state): State<PublicRead>, request: Request) -> Result<Response, Error> {
    let config = state.edgebox.as_ref().expect("configured Edgebox routes");
    let snapshot = state.current(config.namespace, &config.name).await?;
    let release = snapshot.release.record();
    let member = |role| {
        release
            .artifacts
            .iter()
            .find(|artifact| artifact.role.as_str() == role)
            .ok_or(LookupError::Unavailable)
    };

    let (artifact, filename, media) = match request.uri().path() {
        IMAGE => {
            let image = member("image")?;
            (image, image.filename.as_str(), "application/octet-stream")
        }
        CHECKSUM => (member("checksum")?, "edgebox.img.xz.sha256", "text/plain"),
        MANIFEST => (member("manifest")?, "edgebox.img.xz.manifest", "text/plain"),
        LATEST => {
            let image = member("image")?;
            let checksum = member("checksum")?;
            let manifest = member("manifest")?;
            let commit = release.commit.as_ref().ok_or(LookupError::Unavailable)?;
            let base = format!(
                "{}/publications/v1/{}/{}/releases/{}",
                config.origin,
                config.namespace,
                config.name,
                snapshot.release.id()
            );
            let permanent = |artifact: &Artifact| format!("{base}/{}", artifact.filename);
            let old_url = |path| format!("{}{path}", config.origin);
            let record = json!({
                "image_hash": image.root.to_string(),
                "sha_hash": checksum.root.to_string(),
                "manifest_hash": manifest.root.to_string(),
                "sha256": image.sha256.to_string(),
                "bytes": image.length,
                "image_name": image.filename.as_str(),
                "git_commit": commit.to_string(),
                "download": old_url(IMAGE),
                "sha256_url": old_url(CHECKSUM),
                "manifest_url": old_url(MANIFEST),
                "publication": {
                    "namespace": config.namespace.to_string(),
                    "name": config.name.as_str(),
                    "sequence": snapshot.head.record().seq,
                    "release_id": snapshot.release.id().to_string(),
                    "download": permanent(image),
                    "sha256_url": permanent(checksum),
                    "manifest_url": permanent(manifest),
                },
            });
            return Ok(json_entity(&record));
        }
        _ => return Err(LookupError::Absent.into()),
    };
    Ok(state
        .attachment(request, artifact, filename, media, true)
        .await)
}

fn json_entity(record: &Value) -> Response {
    let mut bytes = serde_json::to_vec_pretty(record).expect("JSON values are serializable");
    bytes.push(b'\n');
    entity(bytes, "application/json", Some("no-cache"))
}
