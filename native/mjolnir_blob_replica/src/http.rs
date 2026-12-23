// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{Interval, MemberId, Pin, Source, SourceError};
use mjolnir_blob_http::HttpSource;
use std::io::Read;

/// A trusted configuration maps this approved member to one fixed gateway.
/// Only use for objects authorized for anonymous access at this origin.
/// Fleet reserves and charges the wire bytes and verifies every proof.
pub struct GatewaySource {
    pub member: MemberId,
    pub gateway: HttpSource,
}

impl Source for GatewaySource {
    fn id(&self) -> MemberId {
        self.member
    }

    fn proof_body<'a>(
        &'a self,
        pin: &Pin,
        at: Interval,
    ) -> Result<Box<dyn Read + 'a>, SourceError> {
        let reader = self
            .gateway
            .unverified_proof(pin, at)
            .map_err(|e| SourceError(e.to_string()))?;
        Ok(Box::new(reader))
    }
}
