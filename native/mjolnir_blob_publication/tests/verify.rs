//! Authority, time, sequence and client resolution rules.
//!
//! SPDX-License-Identifier: MIT OR Apache-2.0

mod common;

use common::*;
use mjolnir_blob_publication::*;

fn request(intent: &UploadIntent) -> (Audience, BlobRoot, u64) {
    (intent.aud.clone(), intent.root, intent.length)
}

fn check_upload(intent: &UploadIntent, signer: &SoftwareSigner) -> Result<Permit, VerifyError> {
    let (audience, root, length) = request(&upload());
    current(&authority()).authorize_upload(
        &sign(intent, signer),
        &UploadRequest {
            audience: &audience,
            root,
            length,
        },
        NOW,
    )
}

// --- authority ---------------------------------------------------------------

#[test]
fn authority_must_match_the_pinned_namespace() {
    // Valid in its own namespace, signed by its own owner.
    let foreign = Authority::first(&public(&stranger()), NOW, NOW + DAY, vec![]);
    let foreign = sign(&foreign, &stranger());
    assert_eq!(
        verifier().authority(foreign, NOW),
        Err(VerifyError::NamespaceMismatch)
    );

    let sites = NamespaceId::from_bytes(*blake3::hash(public(&owner()).as_bytes()).as_bytes());
    assert_eq!(
        Verifier::new(sites, Policy::default()).authority(sign(&authority(), &owner()), NOW),
        Err(VerifyError::NamespaceMismatch)
    );
}

#[test]
fn authority_time_bounds() {
    let policy = Policy::default();
    let check = |issued, expires, now| {
        let mut record = authority();
        (record.issued, record.expires) = (issued, expires);
        verifier()
            .authority(sign(&record, &owner()), now)
            .map(|_| ())
    };
    assert_eq!(check(NOW, NOW + 10, NOW + 9), Ok(()));
    assert_eq!(
        check(NOW, NOW + 10, NOW + 10),
        Err(VerifyError::AuthorityExpired),
        "skew never extends an expiry"
    );
    let skew = policy.clock_skew;
    assert_eq!(check(NOW + skew, NOW + DAY, NOW), Ok(()));
    assert_eq!(
        check(NOW + skew + 1, NOW + DAY, NOW),
        Err(VerifyError::IssuedInFuture)
    );
    let longest = policy.max_authority_lifetime;
    assert_eq!(check(NOW, NOW + longest, NOW), Ok(()));
    assert_eq!(
        check(NOW, NOW + longest + 1, NOW),
        Err(VerifyError::LifetimeTooLong)
    );
    assert_eq!(check(0, u64::MAX, NOW), Err(VerifyError::LifetimeTooLong));
}

#[test]
fn a_held_authority_still_expires() {
    let current = current(&authority());
    let expires = current.authority().record().expires;
    assert_eq!(
        current.permit(&public(&owner()), &image_name(), Operation::Head, expires),
        Err(VerifyError::AuthorityExpired)
    );
}

// --- delegation --------------------------------------------------------------

#[test]
fn a_ci_key_has_only_its_rights() {
    let authority = current(&authority());
    let expected = Permit {
        signer: SignerRole::Delegate,
        valid_until: NOW + 200 * DAY,
    };
    assert_eq!(
        authority.authorize_release(&sign(&release(), &ci()), NOW),
        Ok(expected)
    );
    assert_eq!(
        authority.authorize_head(&sign(&head(), &ci()), NOW),
        Ok(expected)
    );
    assert_eq!(check_upload(&upload(), &ci()), Ok(expected));

    assert_eq!(
        authority.authorize_withdrawal(&sign(&withdrawal(), &ci()), NOW),
        Err(VerifyError::OperationNotGranted(Operation::Withdraw))
    );
    assert_eq!(
        authority
            .authorize_withdrawal(&sign(&withdrawal(), &owner()), NOW)
            .unwrap()
            .signer,
        SignerRole::Owner
    );
    assert_eq!(
        authority.authorize_release(&sign(&release(), &stranger()), NOW),
        Err(VerifyError::NotDelegated)
    );
}

#[test]
fn each_operation_needs_its_own_right() {
    let all = [
        Operation::Upload,
        Operation::Release,
        Operation::Head,
        Operation::Withdraw,
    ];
    for granted in all {
        let mut record = authority();
        record.delegates[0].ops = [granted].into();
        let authority = current(&record);
        for asked in all {
            let result = authority.permit(&public(&ci()), &image_name(), asked, NOW);
            if asked == granted {
                assert!(result.is_ok());
            } else {
                assert_eq!(result, Err(VerifyError::OperationNotGranted(asked)));
            }
        }
    }
}

#[test]
fn delegate_names_match_exactly() {
    let authority = current(&authority());
    for other in ["edgebox", "edgebox-image2", "edgebox-imag", "other"] {
        let mut record = release();
        record.name = name(other);
        assert_eq!(
            authority.authorize_release(&sign(&record, &ci()), NOW),
            Err(VerifyError::NameNotGranted),
            "{other}"
        );
        assert!(authority
            .authorize_release(&sign(&record, &owner()), NOW)
            .is_ok());
    }
}

#[test]
fn delegate_time_bounds() {
    let mut record = authority();
    record.delegates[0].nbf = NOW + 1000;
    record.delegates[0].exp = NOW + 2000;
    let authority = current(&record);
    let at = |now| authority.permit(&public(&ci()), &image_name(), Operation::Head, now);
    assert_eq!(at(NOW + 699), Err(VerifyError::DelegateNotYetValid));
    assert!(at(NOW + 700).is_ok());
    assert!(at(NOW + 1999).is_ok());
    assert_eq!(at(NOW + 2000), Err(VerifyError::DelegateExpired));
}

#[test]
fn removing_a_delegate_ends_its_rights_and_its_head() {
    let before = current(&authority());
    let release = sign(&release(), &ci());
    let head = sign(&head(), &ci());
    assert!(before.authorize_head(&head, NOW).is_ok());

    let removal = sign(&authority_2(), &owner());
    assert_eq!(
        check_advance(Some(before.authority()), &removal),
        Ok(Advance::New)
    );
    let after = verifier().authority(removal, NOW).unwrap();
    for result in [
        after.authorize_head(&head, NOW),
        after.authorize_release(&release, NOW),
    ] {
        assert_eq!(result, Err(VerifyError::NotDelegated));
    }

    // The owner re-signs. The removed key's release stays usable through it.
    let renewed = Head::following(&head, &release, NOW, NOW + DAY).unwrap();
    let renewed = sign(&renewed, &owner());
    assert!(after.authorize_head(&renewed, NOW).is_ok());
    assert_eq!(check_head_target(&renewed, &release), Ok(()));
}

// --- namespace binding -------------------------------------------------------

#[test]
fn records_from_another_namespace_are_refused_for_every_kind() {
    // The stranger owns this namespace and also delegates to the same CI key.
    let mut foreign = Authority::first(&public(&stranger()), NOW, NOW + DAY, vec![delegate()]);
    foreign.delegates[0].ops.insert(Operation::Withdraw);
    let foreign = Verifier::new(foreign.ns, Policy::default())
        .authority(sign(&foreign, &stranger()), NOW)
        .unwrap();

    let (audience, root, length) = request(&upload());
    let expected = UploadRequest {
        audience: &audience,
        root,
        length,
    };
    for result in [
        foreign.authorize_release(&sign(&release(), &ci()), NOW),
        foreign.authorize_head(&sign(&head(), &ci()), NOW),
        foreign.authorize_withdrawal(&sign(&withdrawal(), &ci()), NOW),
        foreign.authorize_upload(&sign(&upload(), &ci()), &expected, NOW),
    ] {
        assert_eq!(result, Err(VerifyError::NamespaceMismatch));
    }
}

// --- release and head limits -------------------------------------------------

#[test]
fn release_retention_and_creation_bounds() {
    let policy = Policy::default();
    let authority = current(&authority());
    let check = |created: u64, retain_until: u64| {
        let mut record = release();
        (record.created, record.retain_until) = (created, retain_until);
        authority
            .authorize_release(&sign(&record, &ci()), NOW)
            .map(|_| ())
    };
    assert_eq!(check(NOW, NOW + policy.max_retention), Ok(()));
    assert_eq!(
        check(NOW, NOW + policy.max_retention + 1),
        Err(VerifyError::RetentionTooLong)
    );
    // Post-dating `created` cannot stretch retention.
    let later = NOW + policy.clock_skew + 1;
    assert_eq!(check(later, later), Err(VerifyError::IssuedInFuture));
}

#[test]
fn heads_do_not_outlive_their_limits() {
    let mut record = authority();
    record.expires = NOW + 50 * DAY;
    record.delegates[0].exp = NOW + 40 * DAY;
    let authority = current(&record);
    let check = |days: u64, signer: &SoftwareSigner| {
        let mut record = head();
        (record.issued, record.expires) = (NOW, NOW + days * DAY);
        authority
            .authorize_head(&sign(&record, signer), NOW)
            .map(|_| ())
    };
    assert_eq!(check(40, &ci()), Ok(()));
    assert_eq!(check(41, &ci()), Err(VerifyError::OutlivesDelegate));
    assert_eq!(check(50, &owner()), Ok(()));
    assert_eq!(check(51, &owner()), Err(VerifyError::OutlivesAuthority));
    assert_eq!(check(91, &owner()), Err(VerifyError::LifetimeTooLong));
}

#[test]
fn head_expiry_and_lifetime_are_configurable() {
    let head = sign(&head(), &ci());
    let expires = head.record().expires;
    let default = current(&authority());
    assert!(default.authorize_head(&head, expires - 1).is_ok());
    assert_eq!(
        default.authorize_head(&head, expires),
        Err(VerifyError::Expired)
    );

    let policy = Policy {
        max_head_lifetime: 7 * DAY,
        ..Policy::default()
    };
    let strict = Verifier::new(ns(), policy)
        .authority(sign(&authority(), &owner()), NOW)
        .unwrap();
    assert_eq!(
        strict.authorize_head(&head, NOW),
        Err(VerifyError::LifetimeTooLong)
    );
}

// --- upload ------------------------------------------------------------------

#[test]
fn an_upload_intent_fits_one_request() {
    type Change = fn(&mut UploadIntent);
    let cases: [(Change, VerifyError); 7] = [
        (
            |i| i.aud = Audience::new("https://ingest.example/v2").unwrap(),
            VerifyError::AudienceMismatch,
        ),
        (
            |i| i.root = BlobRoot::from_bytes([9; 32]),
            VerifyError::RootMismatch,
        ),
        (|i| i.length += 1, VerifyError::LengthMismatch),
        (|i| i.expires = NOW, VerifyError::Expired),
        (|i| i.expires = NOW + 601, VerifyError::LifetimeTooLong),
        (|i| i.expires = u64::MAX, VerifyError::LifetimeTooLong),
        (|i| i.name = name("other"), VerifyError::NameNotGranted),
    ];
    for (change, error) in cases {
        let mut intent = upload();
        change(&mut intent);
        assert_eq!(check_upload(&intent, &ci()), Err(error));
    }
    let mut intent = upload();
    intent.expires = NOW + 600;
    assert!(check_upload(&intent, &ci()).is_ok());
    assert_eq!(
        check_upload(&upload(), &stranger()),
        Err(VerifyError::NotDelegated)
    );
}

// --- links between records ---------------------------------------------------

#[test]
fn heads_and_withdrawals_name_one_exact_release() {
    let release = sign(&release(), &ci());
    let head = sign(&head(), &ci());
    let withdrawal = sign(&withdrawal(), &owner());
    assert_eq!(check_head_target(&head, &release), Ok(()));
    assert_eq!(check_withdrawal_target(&withdrawal, &release), Ok(()));

    let mut other = release.record().clone();
    other.build += 1;
    let other = sign(&other, &ci());
    assert_eq!(
        check_head_target(&head, &other),
        Err(VerifyError::ReleaseMismatch)
    );
    assert_eq!(
        check_withdrawal_target(&withdrawal, &other),
        Err(VerifyError::ReleaseMismatch)
    );

    // Same owner, correct ID, but the head claims another name.
    let mut renamed = head.record().clone();
    renamed.name = name("edgebox-tools");
    let renamed = sign(&renamed, &ci());
    assert_eq!(
        check_head_target(&renamed, &release),
        Err(VerifyError::NameMismatch)
    );
    assert_eq!(
        Head::following(&renamed, &release, NOW, NOW + 1),
        Err(VerifyError::NameMismatch)
    );
}

// --- service sequence rule ---------------------------------------------------

fn head_at(seq: u64, prev: Option<RecordId>, expires: u64) -> Signed<Head> {
    let record = Head {
        seq,
        prev,
        expires,
        ..head()
    };
    sign(&record, &owner())
}

#[test]
fn heads_advance_by_exactly_one() {
    let before = head_at(6, Some(RecordId::from_bytes([6; 32])), NOW + 1);
    let current = head_at(7, Some(before.id()), NOW + 1);
    let conflict = Err(VerifyError::SequenceConflict {
        current_seq: 7,
        current_id: current.id(),
    });

    let next = head_at(8, Some(current.id()), NOW + 1);
    assert_eq!(check_advance(Some(&current), &next), Ok(Advance::New));
    assert_eq!(
        check_advance(Some(&current), &current),
        Ok(Advance::Unchanged)
    );
    assert_eq!(check_advance(Some(&current), &before), conflict);
    let rival = head_at(7, Some(before.id()), NOW + 2);
    assert_eq!(check_advance(Some(&current), &rival), conflict);
    let skipped = head_at(9, Some(current.id()), NOW + 1);
    assert_eq!(check_advance(Some(&current), &skipped), conflict);
    let unlinked = head_at(8, Some(before.id()), NOW + 1);
    assert_eq!(
        check_advance(Some(&current), &unlinked),
        Err(VerifyError::WrongPredecessor)
    );

    // The loser of a race sees the winner.
    let loser = head_at(8, Some(current.id()), NOW + 2);
    assert_eq!(
        check_advance(Some(&next), &loser),
        Err(VerifyError::SequenceConflict {
            current_seq: 8,
            current_id: next.id(),
        })
    );
}

#[test]
fn the_first_record_has_sequence_one() {
    assert_eq!(check_advance(None, &sign(&head(), &ci())), Ok(Advance::New));
    assert_eq!(
        check_advance(None, &sign(&head_2(), &ci())),
        Err(VerifyError::NotFirst)
    );
}

#[test]
fn another_signature_cannot_replace_a_committed_record() {
    let committed = sign(&head(), &ci());
    let replacement = sign(&head(), &owner());
    assert_eq!(committed.id(), replacement.id());
    assert_eq!(
        check_advance(Some(&committed), &replacement),
        Err(VerifyError::ReplacementSignature)
    );
}

#[test]
fn chains_do_not_cross_names_or_namespaces() {
    let current = sign(&head(), &ci());
    let mut other = head_2();
    other.name = name("edgebox-tools");
    assert_eq!(
        check_advance(Some(&current), &sign(&other, &ci())),
        Err(VerifyError::NameMismatch)
    );
    let mut other = head_2();
    other.ns = public(&stranger()).namespace();
    assert_eq!(
        check_advance(Some(&current), &sign(&other, &ci())),
        Err(VerifyError::NamespaceMismatch)
    );
}

#[test]
fn an_exhausted_sequence_is_an_error() {
    let last = head_at(u64::MAX, Some(RecordId::from_bytes([1; 32])), NOW + 1);
    assert_eq!(
        Head::following(&last, &sign(&release(), &ci()), NOW, NOW + 1),
        Err(VerifyError::SequenceExhausted)
    );
    let first = sign(&head(), &ci());
    assert!(matches!(
        check_advance(Some(&last), &first),
        Err(VerifyError::SequenceConflict { .. })
    ));
}

// --- client ------------------------------------------------------------------

#[test]
fn clients_remember_the_highest_sequence() {
    let seven = head_at(7, Some(RecordId::from_bytes([6; 32])), NOW + 1);
    let eight = head_at(8, Some(seven.id()), NOW + 1);
    let accepted = Some(Checkpoint::of(&eight));

    assert_eq!(check_remembered(None, &seven), Ok(Freshness::FirstContact));
    assert_eq!(check_remembered(accepted, &eight), Ok(Freshness::Same));
    assert_eq!(
        check_remembered(accepted, &seven),
        Err(VerifyError::Rollback {
            accepted: 8,
            received: 7
        })
    );
    let rival = head_at(8, Some(seven.id()), NOW + 2);
    assert_eq!(
        check_remembered(accepted, &rival),
        Err(VerifyError::Conflict)
    );
    let nine = head_at(9, Some(eight.id()), NOW + 1);
    assert_eq!(check_remembered(accepted, &nine), Ok(Freshness::Newer));
    let forked = head_at(9, Some(rival.id()), NOW + 1);
    assert_eq!(
        check_remembered(accepted, &forked),
        Err(VerifyError::Conflict)
    );
    let gap = head_at(12, Some(nine.id()), NOW + 1);
    assert_eq!(check_remembered(accepted, &gap), Ok(Freshness::Newer));
}

struct Answer {
    authority: Signed<Authority>,
    head: Signed<Head>,
    release: Signed<Release>,
}

impl Answer {
    fn new() -> Self {
        Self {
            authority: sign(&authority(), &owner()),
            head: sign(&head_2(), &ci()),
            release: sign(&release(), &ci()),
        }
    }

    fn resolve(self, change: impl Fn(&mut ResolveRequest<'_>)) -> Result<Resolved, VerifyError> {
        let name = image_name();
        let mut request = ResolveRequest {
            name: &name,
            accepted_authority: None,
            accepted_head: None,
            minimum_head_seq: None,
        };
        change(&mut request);
        verifier().resolve(self.authority, self.head, self.release, &request, NOW)
    }
}

#[test]
fn resolution_verifies_the_whole_chain() {
    let resolved = Answer::new().resolve(|_| {}).unwrap();
    assert_eq!(resolved.release().record(), &release());
    assert_eq!(resolved.head_checkpoint().seq, 2);
    let (authority, head) = (resolved.authority_checkpoint(), resolved.head_checkpoint());
    let again = Answer::new().resolve(|r| {
        r.accepted_authority = Some(authority);
        r.accepted_head = Some(head);
        r.minimum_head_seq = Some(2);
    });
    assert_eq!(again, Ok(resolved));
}

#[test]
fn resolution_refuses_rollback_of_head_or_authority() {
    let later = Checkpoint {
        seq: 3,
        id: RecordId::from_bytes([3; 32]),
    };
    assert_eq!(
        Answer::new().resolve(|r| r.accepted_head = Some(later)),
        Err(VerifyError::Rollback {
            accepted: 3,
            received: 2
        })
    );
    // A server that hides a removal by serving the old authority.
    let removal = Checkpoint::of(&sign(&authority_2(), &owner()));
    assert_eq!(
        Answer::new().resolve(|r| r.accepted_authority = Some(removal)),
        Err(VerifyError::Rollback {
            accepted: 2,
            received: 1
        })
    );
    assert_eq!(
        Answer::new().resolve(|r| r.minimum_head_seq = Some(3)),
        Err(VerifyError::BelowMinimum {
            minimum: 3,
            received: 2
        })
    );
}

#[test]
fn resolution_refuses_substituted_parts() {
    let mut answer = Answer::new();
    answer.authority = sign(&authority_2(), &owner());
    assert_eq!(
        answer.resolve(|_| {}),
        Err(VerifyError::NotDelegated),
        "head signed by a removed delegate"
    );

    let mut answer = Answer::new();
    let mut other = release();
    other.build += 1;
    answer.release = sign(&other, &ci());
    assert_eq!(answer.resolve(|_| {}), Err(VerifyError::ReleaseMismatch));

    let tools = name("edgebox-tools");
    let result = verifier().resolve(
        sign(&authority(), &owner()),
        sign(&head_2(), &ci()),
        sign(&release(), &ci()),
        &ResolveRequest {
            name: &tools,
            accepted_authority: None,
            accepted_head: None,
            minimum_head_seq: None,
        },
        NOW,
    );
    assert_eq!(result, Err(VerifyError::NameMismatch));
}

#[test]
fn resolution_refuses_a_restricted_release() {
    let release = sign(&restricted(), &owner());
    let answer = Answer {
        authority: sign(&authority(), &owner()),
        head: sign(&Head::first(&release, NOW, NOW + DAY), &owner()),
        release,
    };
    let name = name("guild-notes");
    let result = verifier().resolve(
        answer.authority,
        answer.head,
        answer.release,
        &ResolveRequest {
            name: &name,
            accepted_authority: None,
            accepted_head: None,
            minimum_head_seq: None,
        },
        NOW,
    );
    assert_eq!(result, Err(VerifyError::NotPublic));
}
