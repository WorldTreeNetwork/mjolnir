// SPDX-License-Identifier: AGPL-3.0-or-later

use std::{io, net::SocketAddr, sync::Arc};

use axum::{
    body::Body,
    extract::{ConnectInfo, Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post, put},
    Json, Router,
};
use futures_util::StreamExt;
use mjolnir_blob_publication::{Signed, UploadIntent};
use serde::{Deserialize, Serialize};

use super::{Ingest, IngestError};

/// Mount on a dedicated ingest listener with Axum socket ConnectInfo.
/// Forwarded headers are ignored.
pub fn router(ingest: Arc<Ingest>) -> Router {
    Router::new()
        .route("/ingest/v1/challenges", post(challenge))
        .route("/ingest/v1/objects/{root}", put(upload))
        .route(
            "/ingest/v1/receipts/{id}",
            get(recover).head(|| async { StatusCode::METHOD_NOT_ALLOWED }),
        )
        .with_state(ingest)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChallengeQuery {
    receipt: Option<String>,
}

#[derive(Serialize)]
struct ChallengeResponse {
    nonce: String,
    expires: u64,
}

#[derive(Serialize)]
struct ReceiptResponse {
    intent_id: String,
}

#[derive(Serialize)]
struct RecoveredReceipt {
    namespace: String,
    name: String,
    intent_id: String,
    root: String,
    length: u64,
    sha256: String,
    expires: u64,
}

async fn challenge(
    State(ingest): State<Arc<Ingest>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Query(query): Query<ChallengeQuery>,
) -> Result<impl IntoResponse, IngestError> {
    let id = query
        .receipt
        .map(|id| id.parse())
        .transpose()
        .map_err(|_| IngestError::Invalid)?;
    let challenge = ingest.challenge(peer.ip().to_canonical(), id)?;
    Ok((
        no_store(),
        Json(ChallengeResponse {
            // Nonce uses the same 32-byte Bitcoin base58 encoding as record IDs.
            nonce: mjolnir_blob_door::hash_to_base58(challenge.nonce.as_bytes()),
            expires: challenge.expires,
        }),
    ))
}

async fn upload(
    State(ingest): State<Arc<Ingest>>,
    Path(root): Path<String>,
    headers: HeaderMap,
    body: Body,
) -> Result<impl IntoResponse, IngestError> {
    let root = root.parse().map_err(|_| IngestError::Invalid)?;
    let length = one_header(&headers, header::CONTENT_LENGTH.as_str())
        .filter(|text| text.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|text| text.parse::<u64>().ok())
        .ok_or(IngestError::Invalid)?;
    if headers.contains_key(header::CONTENT_ENCODING)
        || headers.contains_key(header::TRANSFER_ENCODING)
    {
        return Err(IngestError::Invalid);
    }
    let intent = signed(&headers, "mjolnir-upload-intent")?;
    let body = body
        .into_data_stream()
        .map(|chunk| chunk.map_err(io::Error::other));
    let receipt = ingest.upload(&intent, root, length, Box::pin(body)).await?;
    Ok((
        StatusCode::CREATED,
        no_store(),
        Json(ReceiptResponse {
            intent_id: receipt.intent_id.to_string(),
        }),
    ))
}

async fn recover(
    State(ingest): State<Arc<Ingest>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, IngestError> {
    let id = id.parse().map_err(|_| IngestError::Invalid)?;
    let proof = signed(&headers, "mjolnir-receipt-proof")?;
    let receipt = ingest.recover(id, &proof).await?;
    Ok((
        no_store(),
        Json(RecoveredReceipt {
            namespace: receipt.namespace.to_string(),
            name: receipt.name.to_string(),
            intent_id: receipt.intent_id.to_string(),
            root: receipt.root.to_string(),
            length: receipt.length,
            sha256: receipt.sha256.to_string(),
            expires: receipt.expires,
        }),
    ))
}

fn one_header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let mut values = headers.get_all(name).iter();
    let value = values.next()?.to_str().ok()?;
    values.next().is_none().then_some(value)
}

fn signed(headers: &HeaderMap, name: &str) -> Result<Signed<UploadIntent>, IngestError> {
    let text = one_header(headers, name).ok_or(IngestError::Unauthorized)?;
    Signed::from_text(text).map_err(|_| IngestError::Unauthorized)
}

fn no_store() -> [(header::HeaderName, &'static str); 1] {
    [(header::CACHE_CONTROL, "no-store")]
}

impl IntoResponse for IngestError {
    fn into_response(self) -> Response {
        let status = match self {
            Self::Invalid | Self::Body => StatusCode::BAD_REQUEST,
            Self::Unauthorized => StatusCode::FORBIDDEN,
            Self::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            Self::MissingReceipt => StatusCode::NOT_FOUND,
            Self::Timeout => StatusCode::REQUEST_TIMEOUT,
            Self::Capacity | Self::Unavailable | Self::Durable | Self::Spool(_) => {
                StatusCode::SERVICE_UNAVAILABLE
            }
        };
        (status, no_store()).into_response()
    }
}
