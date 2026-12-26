//! Where the signing key comes from: one protected file, or one named ikey
//! identity. The caller picks exactly one. Nothing falls back to another key.
//!
//! SPDX-License-Identifier: MIT OR Apache-2.0

use std::path::{Path, PathBuf};

use clap::builder::NonEmptyStringValueParser;
use mjolnir_blob_publication::{PublicKey, Signer, SoftwareSigner};

use crate::key::load_seed;

/// One explicit choice of signing key.
#[derive(Clone, Copy, Debug)]
pub enum SignerSource<'a> {
    /// Seed file, mode 0600.
    KeyFile(&'a Path),
    /// Reference for the ikey resolver: `NAME`, `wallet:NAME` or `file:PATH`.
    Identity {
        reference: &'a str,
        /// `None` is `IDENTIKEY_WALLET`, then the ikey default.
        wallet: Option<&'a Path>,
        non_interactive: bool,
    },
}

/// Messages never contain input, wallet contents or key material.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SignerError {
    #[error("signing key file was refused")]
    KeyFile,
    #[error("signing identity could not be opened; no other identity was tried")]
    Identity,
    #[error("signing identity must be an Ed25519 key")]
    Algorithm,
}

impl SignerSource<'_> {
    pub(crate) fn open(&self) -> Result<(SoftwareSigner, PublicKey), SignerError> {
        let signer = match *self {
            Self::KeyFile(path) => {
                let mut seed = load_seed(path).map_err(|_| SignerError::KeyFile)?;
                let signer = SoftwareSigner::from_ed25519_seed(seed);
                seed.fill(0);
                signer
            }
            Self::Identity {
                reference,
                wallet,
                non_interactive,
            } => {
                if reference.trim().is_empty() {
                    return Err(SignerError::Identity);
                }
                identikey_wallet::signing::resolve(reference, wallet, non_interactive)
                    .map_err(|_| SignerError::Identity)?
            }
        };
        let public = PublicKey::from_identikey(&signer.classical_public_key())
            .ok_or(SignerError::Algorithm)?;
        Ok((signer, public))
    }
}

/// The identity flags both binaries share. Each binary declares its own key
/// file flag, required without `--identity` and refused with it.
#[derive(clap::Args, Debug)]
pub struct IdentityArgs {
    /// Sign with this ikey wallet identity, or `file:PATH` for a seed file.
    #[arg(short = 'i', long, value_name = "NAME", value_parser = NonEmptyStringValueParser::new())]
    pub identity: Option<String>,
    /// Wallet that holds the identity. Default: $IDENTIKEY_WALLET, then the
    /// ikey default.
    // The resolver reads the variable. Clap would count it as given, and it
    // would then conflict with a key file.
    #[arg(long, value_name = "PATH", requires = "identity")]
    pub wallet: Option<PathBuf>,
    /// Fail instead of asking for a wallet password.
    #[arg(long)]
    pub non_interactive: bool,
}

impl IdentityArgs {
    /// `None` when the flags name no key, or more than one.
    pub fn source<'a>(&'a self, key_file: Option<&'a Path>) -> Option<SignerSource<'a>> {
        match (key_file, self.identity.as_deref()) {
            (Some(path), None) => Some(SignerSource::KeyFile(path)),
            (None, Some(reference)) => Some(SignerSource::Identity {
                reference,
                wallet: self.wallet.as_deref(),
                non_interactive: self.non_interactive,
            }),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exactly_one_source_is_selected() {
        let mut args = IdentityArgs {
            identity: None,
            wallet: None,
            non_interactive: true,
        };
        let file = Path::new("seed");
        assert!(args.source(None).is_none());
        assert!(matches!(
            args.source(Some(file)),
            Some(SignerSource::KeyFile(_))
        ));
        args.identity = Some("owner".into());
        assert!(args.source(Some(file)).is_none());
        assert!(matches!(
            args.source(None),
            Some(SignerSource::Identity {
                reference: "owner",
                non_interactive: true,
                ..
            })
        ));
    }
}
