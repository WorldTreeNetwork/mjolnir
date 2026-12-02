# Local upstream CI repair plan

> **ACTIVE BUILD — local CI repairs authorized; no publication or product pin change**

Tracking: `mjolnir-rurh.12.1.1`; user steer 2026-12-02. No new UI because the
surface is the upstream developer test/build workflow and its retained logs.

## Immutable inputs and preserved evidence

Use base `d49d055e53bebfd6a374ea6696f5e015d287c405` (tree
`cb40f4dcfb637a59b6ac724769f4425d29949e82`). The ingest patch's reviewed tree is
`2033974d06b1e6f91beb650c1b6fe8284ea31e93`; the Cargo.nix generation patch yields
`7e3712eca9000316576381f2141dfbd217f8007e`. Exact patch hashes and previous
commits remain in `handoff.md` and `ci-log.md`. Do not rewrite those records.

The last full `just ci --all` result remains exit 1. The matched worklet test
fails on both base and port with the same installed Bun lock and local Vite
resolution. The `laced_opus_frames` and earlier passthrough failures occurred in
full runs but passed in isolation on both trees; no cause is established. Base
and port flake dry-runs identify the same failing kernel-modules derivation;
that is not a completed failing base build. `check cargo_nix` already passed
after generation and does not need an unrelated repair.

## Repair boundaries

1. Preserve a base control and port checkout with exact source/lock/toolchain
   identities. Use the prepared scripts and persistent Nix store where valid;
   verify inputs rather than trusting stale scratch names or binaries.
2. Reproduce the worklet connection failure with server readiness/bind/address
   evidence. Repair the actual defect, not the assertion, and run both controls.
3. Diagnose the shared `modules.cer` copy failure at its named derivation. Prefer
   the smallest local packaging correction. Keep any dependency/flake change
   separate and reviewable; do not silently upgrade the product's moq pin.
4. Run the relevant combined Rust context for the isolated-pass/full-run-fail
   cases. Retain the uncertainty if they do not reproduce. Do not remove tests,
   mark them ignored, weaken assertions or label them preexisting solely because
   the port did not edit their files.
5. After targeted repairs pass, run the prescribed strict
   `nix develop --accept-flake-config --command just ci --all` on the exact final
   series. A focused pass or infrastructure diagnosis does not replace this gate.

Keep repair patches separate from the accepted ingest patch and generated
Cargo.nix change, with clean apply/reverse checks, exact resulting tree and
review notes. A runtime/ABI/protocol/security change or broad dependency upgrade
requires its own explicit architecture review before being incorporated.

## Host and publication boundaries

Serialize heavy Framework work after the active gateway tests and C2 media
validation. Inspect existing jobs before claiming the slot; no duplicate builds,
shared-process kills, host DNS/firewall changes or discarded caches. Use the
existing isolated container controls and bounded resource settings where still
valid; no privileged container as a shortcut. A source preparation task can run
locally while the slot is occupied.

No upstream issue, PR, fork push or other publication is authorized. The
WorldTreeNetwork fork remains the intended eventual submission source, subject
to a named submitter's separate authorization. No production build, deployment,
operator enablement or local accepted carry replacement is part of this repair.

## Acceptance

Independent review checks the exact repair series, full-CI result, base/port
classifications and retained failed evidence. U1 and U2 remain open until their
recorded criteria are actually satisfied. If an external prerequisite blocks a
strict pass, report that specific blocker rather than masking or waiving it.
