# 0026. One certificate store, reached by request

2026-12-30 · Accepted, live in production since 2026-12-30 with an empty
allow-list · Bead `mjolnir-08hs.2`

The controller obtains the certificate of a custom domain or a site alias. It
starts a one-shot (`mjolnir-gateway cert issue`), copies the PEM
files to `/etc/mjolnir/certs`, and edits a `[[cert]]` block into
`gateway.toml`. A nightly timer renews one such block a day. The gateway's own
issuer, which keeps one certificate per name in its store
([ADR 0024](0024-gateway-apex-certs.md)), knew DNS-01 only.

This change gives the gateway's issuer HTTP-01 and lets the controller ask it
for a name. It is a trial for at most 16 names that an operator picks. The 27
existing `[[cert]]` blocks stay as they are. The full argument is decisions D1
to D12 of the
[design](../../openspec/changes/add-one-certificate-store/design.md).

## Decision

**One orderer for a name in the store.** The issuer of the running gateway is
the only program that orders for a name whose certificate is in
`acme/names/<name>/`, and the only one that writes a bundle there.

**Every name has one declared issuer.** The first rule that applies decides:
the pin (`dns-01`), a `[[cert]]` block (`manual`), a `[[domain]]` by its new key
`certificates` (`dns-01`, `http-01` or `none`), a certificate request
(`http-01`). A name that the base file yields without an issuer is reserved,
and a request for it orders nothing.

**The controller asks through one file.** `/etc/mjolnir/cert-requests.json`
holds the requested names and the names being withdrawn. One controller process,
`Mjolnir.Gateway.CertRequests`, writes it, whole and durably, with new random
bytes in every write. The gateway reports the digest of the list in force, so an
equal digest speaks of the newest hand-over. The file is not part of the
configuration digest, and a request edits no configuration.

**An allow-list gates admission.** `MJOLNIR_CERT_STORE_NAMES` holds exact
hostnames, at most 16, and is empty by default. A name off the list takes the
old path. The list does not gate renewal: a requested name is renewed until it
is withdrawn.

**A claimed name is refused on the old path.** A name is claimed while it is
requested or being withdrawn. The one-shot and the nightly renewal read one
published value and call no process. When it is not known which names are
claimed, both refuse every name.

**The end of a request is not permission.** The old path may take a name only
after one answer of the gateway showed no request, no automatic owner in the
base file and no running turn, and after the final write was durable. A name
that the base file orders is held (`base_held`) and stays claimed.

**Two records per name.** `authority` says who may replace the certificate.
`provenance.json` says what produced it and is only reported. A certificate is
replaced only by a newer valid one for that name.

**Certificate answers come from the serving socket** of
[ADR 0025](0025-controller-asks-running-gateway.md), by a second read-only
operation, `certificates`. There is no fallback. Without an answer the
controller says nothing positive, admits no new name and completes no
withdrawal.

## Consequences

- With an empty allow-list and no requests file the controller behaves as
  before, from the moment its first look at the path has answered. A call or a
  renewal in the first thirty seconds after a start can differ once.
- A request persists. Nothing withdraws it when its app or alias goes away. Each
  proof name therefore has an owner and a review date.
- A requests file that cannot be read or synced at a start stops every one-shot
  issue and the nightly renewal of every block. The renewal unit then fails. A
  failed read or sync clears by itself when the disk answers again. With an empty
  list and no file this cannot happen.
- A requests file that goes away releases no name in the life of a controller
  (amendment 8, live since 2026-12-30 21:31 UTC). When a controller finds a
  damaged file before it has resolved its value, or finds the file gone while
  names from it are claimed, the value stays unresolved (`unreadable` or `lost`)
  until the controller is started anew. The way out is the by-hand procedure,
  which ends on the gateway's hand-over line. The price is that no block renews
  meanwhile. A restart or a deploy outside that procedure drops the protection,
  and nothing prevents one yet (`mjolnir-08hs.24`).
- The saved controller release and the saved gateway know nothing of a claim.
  Zero claims come before either is installed. A switch under a live claim is an
  incident, and nothing bounds the orders in it.
- During the trial the base file is frozen. The one permitted edit removes an
  automatic owner, through `Mjolnir.Gateway.Certs.remove_automatic_owner/3`. An
  entry deleted from a shell can come back, written by an install that had
  already read the file.
- The account's wait after a failed setup no longer ends when the Cloudflare
  token changes. A restart of the gateway ends it. This replaces that sentence
  of ADR 0024.
- The limit of ten first certificates in sixty minutes is counted in memory and
  a restart clears it.

The operator's procedures are in the
[runbook](../runbooks/application-releases.md#the-certificate-store).

## Rejected

- **The controller goes on running the one-shot and installs its result in the
  store.** Two programs would write bundles, and renewal would stay in the
  nightly queue where one failing host stops the rest (`mjolnir-l2g1`).
- **Two orderers for a name that left the allow-list.** Accepted only for a
  switch to a release that cannot know the requests file.
- **A write command on the gateway's socket.** The socket only reads.
- **A `[[certificate]]` table in a drop-in.** Requests would enter the route
  digest and disturb route publications.
- **Issuing for every app domain and alias without a request.** It multiplies
  orders and widens `mjolnir-nq5x`.
- **Completing a withdrawal after a pause, or on an idle issuer.** A reload can
  be late by any time, and idle does not say what the issuer does next.
- **Moving the 27 blocks in this change.** Their migration has open problems of
  its own.

## Not covered

| Not covered | Owner |
|---|---|
| The existing `[[cert]]` blocks, the nightly timer, admission of any name | `add-certificate-handover` (`mjolnir-08hs.8`) |
| Dropping the pin | `mjolnir-xies` |
| Whether an app owner is entitled to a hostname, and withdrawal when a binding ends | `mjolnir-nq5x` |
| A name without a request that an edit of the base file gives an automatic owner: the old path does not refuse it | the frozen base file, then the handover |

## Production (2026-12-30)

The gateway from `b88df5b2` has been live since 17:37 UTC. The controller has
been live since 17:53 UTC, and with the renewal fix from `d0e5289b` since 19:19
UTC. The allow-list is empty and no requests file exists. No certificate has
been issued by request in production; the first proof name is the owner's step
([record](../../openspec/changes/add-one-certificate-store/rollout.md)).
