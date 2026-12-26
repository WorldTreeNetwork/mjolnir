# Offline owner operations

`mjolnir-blob-authority` creates the owner and CI keys and signs the records
only the owner may sign. It opens no sockets. You carry its output files to a
connected machine and post them there.

| Item | Where it may be |
|---|---|
| Owner seed | Offline machine and offline backups only |
| CI seed | Made offline, then moved to the protected publish job |
| Public exports and signed records | Anywhere |

**Losing the owner seed ends the namespace.** Nothing can replace it, and every
client then needs a new pin. Anyone who holds it controls the namespace.

The commands below use key files. To use an ikey wallet identity instead, see
[SIGNERS.md](SIGNERS.md).

The service must be deployed and qualified first. Follow the
[readiness runbook](../../docs/runbooks/blob-production.md).

## Rules the tool enforces

- A seed is read from or written to a file, mode 0600, or read from an ikey
  wallet. It is never an argument and never printed. A new seed needs a directory of yours with mode 0700.
- No output file is ever replaced. Choose a new name for each record.
- A CI key gets `upload`, `release` and `head` for `edgebox-image`, and nothing
  else.
- Each signing command needs the namespace and refuses a key that does not own it.
- A new authority cannot expire before the one it follows.

The tool cannot see the service. It signs the record after the one you give it.

- Keep every committed authority file. The next one needs it as `--current`.
- **Sign one successor for each authority.** If you sign a second, destroy the
  first before you post either. Two valid authorities at one sequence make
  clients report a conflict.

## Prepare

1. On a trusted connected machine, build from a reviewed commit. Run from
   `native/`:

   ```sh
   cargo build --release --locked --manifest-path mjolnir_blob_publish/Cargo.toml \
     --bin mjolnir-blob-authority
   shasum -a 256 mjolnir_blob_publish/target/release/mjolnir-blob-authority
   ```

   Build for the offline machine's OS and CPU. Set `CARGO_TARGET_DIR` only if
   you also change the path above.
2. Copy the binary to the offline machine. Compare its SHA-256 there.
3. Disconnect the machine from every network. Use local storage with full disk
   encryption, not a synced folder or a Git checkout.
4. Run `date -u`. Correct the clock to within a minute. The service refuses
   records dated more than 5 minutes ahead, and the publisher refuses a CI key
   that is not valid yet.
5. Create the working directories:

   ```sh
   umask 077
   mkdir -m 700 owner ci records
   ```

## Create the keys

1. Create the owner key and export its public half:

   ```sh
   mjolnir-blob-authority owner-keygen --out owner/owner.key
   mjolnir-blob-authority public --role owner --key-file owner/owner.key \
     --out records/owner.pub
   ```

2. Write down the `namespace` value on paper. This is what clients and the
   service pin.
3. Copy `owner/owner.key` to two encrypted offline media. Check each copy: run
   `public` on it with a new `--out` name and compare the namespace. The copy
   must be mode 0600 and owned by you.
4. Create the CI key and export its public half:

   ```sh
   mjolnir-blob-authority ci-keygen --out ci/ci-1.key
   mjolnir-blob-authority public --role ci --key-file ci/ci-1.key \
     --out records/ci-1.pub
   ```

Do not back up a CI seed. Replace a lost one by rotation.

## Sign the first authority

The lifetimes are your decision. The limits are 30 to 400 days. A head lasts up
to 90 days but never longer than its CI key, so replace a CI key before it has
90 days left. This example uses 365 and 180 days:

```sh
NS=<namespace from your paper record>
mjolnir-blob-authority first --owner-key-file owner/owner.key --namespace "$NS" \
  --ci-public records/ci-1.pub --authority-days 365 --ci-days 180 \
  --out records/authority-1
```

Compare `public_key` in the output with `records/ci-1.pub`. Then
[post](#post-a-record) `authority-1`. The service must already have
`MANAGED_NAMESPACE` set to this namespace and a sequencer from `provision`.

After it is committed, install `ci/ci-1.key` and `authority-1` in the protected
publish job. Move the seed on encrypted media. Then delete the seed from the
media and the offline machine.

## Post a record

1. Copy only the record and `owner.pub` to the connected machine. Never connect
   media that holds the owner seed.
2. Check the record there. `inspect` needs no key:

   ```sh
   mjolnir-blob-authority inspect --file authority-1 --namespace "$NS"
   ```

   For any later record, add `--authority` with the authority in force. For a
   later authority, that is the one before it.
3. On the managed host, post to the loopback ingest listener:

   ```sh
   curl --silent --show-error --write-out '\n%{http_code}\n' \
     -H 'Content-Type: application/cbor' --data-binary @authority-1 \
     http://127.0.0.1:7225/ingest/v1/records
   ```

| Answer | Meaning |
|---|---|
| 201 | Committed. Compare `id` with the tool's output |
| 200 | These exact bytes were already committed |
| 409 `sequence-conflict` | The state changed. For an authority, stop and find out who signed the current one. For a head, see [Recover a head](#recover-a-head) |
| 409 `validity` | Check the offline clock and the expiry times |
| 503 `outcome-unknown` or a lost connection | Post the same file again. Do not sign another |

Save each committed authority on the offline machine and its backups.

## Save the current state

Do this after every release, renewal and rotation. An expired, withdrawn or
unauthorized head cannot be fetched later.

```sh
BASE="$PUBLIC_ORIGIN/publications/v1/$NS/edgebox-image"
curl --fail --silent --show-error --output "resolve-$(date -u +%Y%m%dT%H%M%SZ)" "$BASE/resolve"
curl --fail --silent --show-error --output "release-$RELEASE_ID" "$BASE/releases/$RELEASE_ID"
```

Record each release ID, build number and commit from the publisher's output.

## Rotate a CI key

The order keeps downloads working. Commit each step before you start the next.

1. Offline, create `ci/ci-2.key` and `records/ci-2.pub` as above.
2. Allow the new key next to the old one:

   ```sh
   mjolnir-blob-authority add-ci --owner-key-file owner/owner.key --namespace "$NS" \
     --current records/authority-1 --ci-public records/ci-2.pub --ci-days 180 \
     --authority-days 365 --out records/authority-2
   ```

   Leave out `--authority-days` to keep the present authority expiry.
3. Pause the publish job. Post `authority-2`.
4. Install `authority-2` and the new seed in the job. The publisher refuses to
   work with an older authority file.
5. Run `mjolnir-blob-publish renew` with the new key. The new key now signs the
   current head.
6. Save a fresh `resolve` file and take it to the offline machine.
7. Remove the old key. The tool refuses if the head would stop being valid:

   ```sh
   mjolnir-blob-authority remove-ci --owner-key-file owner/owner.key --namespace "$NS" \
     --current records/authority-2 --public-key <old CI public key> \
     --resolve resolve-<time> --out records/authority-3
   ```

8. Post `authority-3` and install it in the job. Resume the job and destroy the
   old seed.

To move only the authority expiry, use `extend --current … --authority-days …`,
then post the record and install it in the job.

## Respond to a stolen CI key

The alias stops answering from step 3 until step 6. That is intended. Expect two
offline sessions: the list of bad releases is final only after step 3.

1. Stop the publish job. Save the `resolve` file and each suspect release
   envelope now.
2. Offline, remove the key:

   ```sh
   mjolnir-blob-authority remove-ci --owner-key-file owner/owner.key --namespace "$NS" \
     --current records/authority-3 --public-key <stolen CI public key> \
     --emergency --out records/authority-4
   ```

3. Post `authority-4`. The stolen key can no longer commit anything.
4. List every release that the stolen key published. Do not rely on the current
   alias alone. With the host stopped, run
   `mjolnir-blob-managed inventory` under the managed account, with the
   normal service configuration, namespace and byte quota. Capture stdout
   in a private file. Require successful exit and the final `complete` row.
   Match `signer` to the stolen public key, cross-check withdrawal rows and
   save the relevant `envelope` byte arrays as binary files for inspection.
   Inventory reconciles the catalog and advances the writer epoch. Refresh
   backup and frontier records afterwards. Restart the host for posting.
5. Withdraw each bad release and post the result. **This is permanent**:

   ```sh
   mjolnir-blob-authority withdraw --owner-key-file owner/owner.key --namespace "$NS" \
     --authority records/authority-4 --release release-<id> --release-id <id> \
     --reason "signing key was stolen" --confirm-permanent \
     --out records/withdrawal-<id>
   ```

   The reason is public. Bytes that another live release names stay available.
6. [Recover the head](#recover-a-head) to a release you trust.
7. Add a new CI key with `add-ci`, post that authority and install both in the
   job.

If a release is bad but no key was stolen, do only steps 5 and 6.

## Recover a head

Use this when the head expired, its key was removed or its release was withdrawn.
The owner key signs the next head. While a CI key is still valid and the alias
answers, use `renew` or `rollback` in the publisher instead.

1. If the authority has expired, sign and post an `extend` record first.
2. Choose a release that is still live. Confirm that its permanent URL answers.
   Take the ID, build and commit from your own records.
3. Sign the head from the last saved `resolve` file:

   ```sh
   mjolnir-blob-authority recover-head --owner-key-file owner/owner.key --namespace "$NS" \
     --authority records/authority-4 --release release-<id> --release-id <id> \
     --build <build> --commit <commit> --resolve resolve-<time> \
     --out records/head-recovery-1
   ```

4. Post it. On 409 `sequence-conflict` the saved file was out of date. Find out
   what moved the head. If recovery is still right, sign again with the two
   values from that answer in place of `--resolve`:

   ```sh
     --current-seq <current_seq> --current-id <current_id> --out records/head-recovery-2
   ```

5. Save a fresh `resolve` file. Once a CI key is valid, run `renew` with it.

409 `not-live` or `withdrawn` means the release can no longer be served. Publish
it again as a new release.

## What this cannot recover

- **A lost owner seed.** Create a new namespace and move every client pin.
- **A stolen owner seed.** The thief can sign the next authority. Stop the
  service and move to a new namespace.
- **A lost journal.** These records do not prove the latest state. Follow the
  [managed recovery steps](../mjolnir_blob_managed/README.md#single-host-publication-commands).
- **A head with no saved `resolve` file and no 409 answer.** Its sequence and ID
  are in the journal on the managed host.
