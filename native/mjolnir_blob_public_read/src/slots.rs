// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 World Tree Network Foundation and the Mjolnir contributors

use std::{
    collections::HashMap,
    net::IpAddr,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
};

use axum::{body::Bytes, http::Version, middleware::Next};

use super::*;

#[derive(Clone, Copy)]
pub(crate) struct Client(pub IpAddr);

fn client(request: &Request) -> Option<Client> {
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()?
        .0
        .ip()
        .to_canonical();
    // The host gateway overwrites this field on the first request. A chain,
    // duplicate, or malformed address conveys no trusted client identity.
    if peer.is_loopback() {
        let mut values = request.headers().get_all("x-forwarded-for").iter();
        if let (Some(value), None) = (values.next(), values.next()) {
            if let Some(ip) = value.to_str().ok().and_then(|ip| ip.parse::<IpAddr>().ok()) {
                return Some(Client(ip.to_canonical()));
            }
        }
    }
    Some(Client(peer))
}

#[derive(Clone, Default)]
pub(crate) struct Slots(Arc<Mutex<Active>>);

#[derive(Default)]
struct Active {
    total: usize,
    by_client: HashMap<IpAddr, usize>,
}

impl Slots {
    fn acquire(&self, Client(ip): Client) -> Option<Slot> {
        let mut active = self.0.lock().expect("public slot lock");
        if active.total >= 32 || active.by_client.get(&ip).copied().unwrap_or(0) >= 4 {
            return None;
        }
        active.total += 1;
        *active.by_client.entry(ip).or_default() += 1;
        Some(Slot {
            slots: self.clone(),
            ip,
        })
    }
}

struct Slot {
    slots: Slots,
    ip: IpAddr,
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut active = self.slots.0.lock().expect("public slot lock");
        active.total -= 1;
        let count = active
            .by_client
            .get_mut(&self.ip)
            .expect("active public client");
        *count -= 1;
        if *count == 0 {
            active.by_client.remove(&self.ip);
        }
    }
}

struct SlottedBody {
    body: Body,
    slot: Option<Slot>,
}

impl http_body::Body for SlottedBody {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<Result<http_body::Frame<Bytes>, Self::Error>>> {
        let this = self.get_mut();
        let frame = Pin::new(&mut this.body).poll_frame(context);
        if matches!(frame, Poll::Ready(None | Some(Err(_)))) {
            this.slot.take();
        }
        frame
    }

    fn size_hint(&self) -> http_body::SizeHint {
        self.body.size_hint()
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }
}

pub(crate) async fn limit(
    State(slots): State<Slots>,
    mut request: Request,
    next: Next,
) -> Response {
    let http1 = matches!(request.version(), Version::HTTP_10 | Version::HTTP_11);
    let head = request.method() == Method::HEAD;
    let mut response = if !http1 {
        (StatusCode::HTTP_VERSION_NOT_SUPPORTED, "http1-required").into_response()
    } else if let Some(client) = client(&request) {
        if let Some(slot) = slots.acquire(client) {
            request.extensions_mut().insert(client);
            let (parts, body) = next.run(request).await.into_parts();
            Response::from_parts(
                parts,
                Body::new(SlottedBody {
                    body,
                    slot: Some(slot),
                }),
            )
        } else {
            let mut response = Error::Lookup(LookupError::Unavailable).into_response();
            set(&mut response, header::RETRY_AFTER, "1");
            response
        }
    } else {
        Error::Lookup(LookupError::Unavailable).into_response()
    };
    if http1 {
        set(&mut response, header::CONNECTION, "close");
    }
    if head {
        *response.body_mut() = Body::empty();
    }
    response
}
