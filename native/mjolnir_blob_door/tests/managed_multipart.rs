// SPDX-License-Identifier: AGPL-3.0-or-later
use aws_sdk_s3::config::{BehaviorVersion, Credentials, Region, RequestChecksumCalculation};
use axum::{extract::Request, response::IntoResponse, routing::any, Router};
use mjolnir_blob_door::s3::S3Canonical;
use std::{
    io::Write,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::net::TcpListener;

#[tokio::test]
async fn spooled_upload_streams_exact_parts_and_conditions_completion() {
    run(false).await;
    run(true).await;
}
async fn run(versioned: bool) {
    let key = if versioned {
        "managed/uploads/v1/0123456789abcdef0123456789abcdef/data"
    } else {
        "object"
    };
    const PART: usize = 16 * 1024 * 1024;
    let parts = Arc::new(Mutex::new(Vec::new()));
    let captured = parts.clone();
    let app=Router::new().route(&format!("/managed/{key}"),any(move |req:Request| {
        let captured=captured.clone();
        async move {
            let query=req.uri().query().unwrap_or_default().to_owned();
            if query.contains("uploads") {
                return "<InitiateMultipartUploadResult><Bucket>managed</Bucket><Key>object</Key><UploadId>test1</UploadId></InitiateMultipartUploadResult>".into_response();
            }
            if req.method()=="PUT" {
                let data=axum::body::to_bytes(req.into_body(),PART).await.unwrap();
                captured.lock().unwrap().push((query,data.len(),data[0],data[data.len()-1]));
                return ([("etag","\"part\"")],"").into_response();
            }
            assert_eq!(req.method(),"POST");
            assert_eq!(req.headers().contains_key("if-none-match"),!versioned);
            assert!(query.contains("uploadId=test1"));
            ([("x-amz-version-id","exact-version")],"<CompleteMultipartUploadResult><ETag>done</ETag></CompleteMultipartUploadResult>").into_response()
        }
    }));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let client = aws_sdk_s3::Client::from_conf(
        aws_sdk_s3::Config::builder()
            .endpoint_url(format!("http://{}", listener.local_addr().unwrap()))
            .force_path_style(true)
            .region(Region::new("us-west-004"))
            .credentials_provider(Credentials::new("test", "test", None, None, "fixture"))
            .request_checksum_calculation(RequestChecksumCalculation::WhenRequired)
            .behavior_version(BehaviorVersion::latest())
            .build(),
    );
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let mut file = tempfile::tempfile().unwrap();
    for _ in 0..256 {
        file.write_all(&[7; 65536]).unwrap();
    }
    file.write_all(b"xy").unwrap();
    tokio::time::timeout(Duration::from_secs(10), async move {
        let file = tokio::fs::File::from_std(file);
        if versioned {
            assert_eq!(
                S3Canonical::put_versioned_spool(
                    client,
                    "managed".into(),
                    key,
                    file,
                    (PART + 2) as u64
                )
                .await
                .unwrap(),
                "exact-version"
            );
        } else {
            S3Canonical::put_spooled_multipart(
                client,
                "managed".into(),
                key,
                file,
                (PART + 2) as u64,
            )
            .await
            .unwrap();
        }
    })
    .await
    .unwrap();
    server.abort();
    let got = parts.lock().unwrap();
    assert_eq!(got.len(), 2);
    for (i, (query, len, first, last)) in got.iter().enumerate() {
        assert!(query.contains(&format!("partNumber={}", i + 1)));
        assert_eq!((*len, *first, *last), [(PART, 7, 7), (2, b'x', b'y')][i]);
    }
}
