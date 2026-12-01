# Runtime artifact review

> **ADVISE:** send-back
> **READER:** gpt-6-astra, fresh user-designated review sub-agent
> **TARGET:** b11231f462c035fa230dfbdd9dd06a0cf4f67cc5
> **SCOPE:** constructed carry artifact only; architecture eb88c59b accepted at e6da96fc

The hashes and reconstructed postimages check out. The artifact is not yet the stripped, reproducible, qualified runtime promised by the accepted inventory. Construction authorization is not artifact acceptance. Keep mjolnir-rurh.4 and both artifact/product gates open. No product pin, wiring, phase, publication, deployment or closure is accepted here.

## Independent checks that passed

Fetched public base 4a6f522483168ace392718d68b58a402533c897d by full hash directly from https://github.com/moq-dev/moq into a newly initialized temporary repository, with depth 1 and no local object alternates. No author objects were required. Preserving Git symlinks, applied the checked-in scripts/patches locally without a build:

- runtime.patch SHA-256: 32f0e486df44824cb810d521229b7d7bb5cd28883bc493296a667f9f052eb2ef.
- test-overlay.patch SHA-256: 77eec3ce68336b5d7e8e2e89a2ae5dbdd3c0649df1215e3443db39659c327863.
- Runtime full Git tree: f270c9ccf2f90f5c42cb981f1eca1223a2e713fe.
- Runtime plus overlay full Git tree: 4f290268c7f6b3405433c903f3527d592759582b.
- Independent apply-evidence.sh reconstruction of all 31 accepted overlays: the same 4f290268c7f6b3405433c903f3527d592759582b. Generated *.orig backups excluded; all other tree paths/modes included.

The overlay restores proof bins, scratch feature/cfg branches, injection, scripted transport faults and tests. Inspected production-path differences retain real datagram send Err release, reservation accounting, writer debt, canonicalization after lock drop, admission ownership, pull gating and pending route behavior. No unrelated functional replacement was found in the split; exact recombination alone does not prove the runtime lacks fixtures (R1).

The production lock lists exactly the 19 moq-source package names in scratch-patch.toml, including transitives. The template omits moq-webrtc; the production manifest points to native/vendor/moq-webrtc 0.3.12, whose manifest retains the pinned moq dependencies. The six iroh-live packages remain 747b1bd0567d2f6b019a89633c04e6561ccac460. b11231f4 changes no production manifest, lock or vendor file, and runtime.patch does not touch rs/moq-webrtc. These are source checks, not a substitute for the missing resolved scratch graph record.

Negative checks reject tracked dirt, an untracked file and a clean wrong HEAD. A controlled missing-destination clone whose default HEAD differs from the base clones successfully and then fails with “HEAD … is not 4a6f…”. An initial local copy accidentally dereferenced .agents/skills; that copy was discarded and all positive tree checks above repeated with symlinks preserved. No result from that invalid copy is used.

## R1 — Strip residual proof machinery from the runtime (blocking)

The accepted runtime-vs-fixture.md explicitly leaves datagram-route-note in spikes and limits the public carry surface. Default-off is insufficient:

- runtime.patch:158–473 adds public demand_watch, global live/note maps, counters, Condvar, and watch/snapshot controls. At 987–1114, route_datagram/insert_routed allocate raw-prefix and decoded Vecs, format scales and copy names before note_route checks ON. Thus the claim of only a relaxed load when off is false. This is source-visible per-packet work, not a measured performance estimate.
- runtime.patch:382–419 exposes process-global set_pending_deadline, arm_metadata_gate and release_metadata_gate, with one global waker slot. These change behavior, not merely observation: a caller can delay every datagram-only TRACK_INFO or alter the agreed two-second queue deadline. Being unarmed by default does not make these production APIs acceptable.
- runtime.patch:3769 and 3940–3961 retain unconditional report-held atomic/mutex work, a public arbitrary report callback and exports. observe.rs retains LAST_ACCOUNT and its per-account-session store (3862–3876). These are additional proof state beyond the acknowledged demand watcher.
- runtime.patch:3600–3635 and 3963–4076 retain the explicitly named scratch slots, MOQ_RELAY_SPIKE_SLOTS environment read, cluster allocation/public setters, and process-global publication despite the real admission callback using a different budget. runtime.patch:2580 onward also exports pull_gate_probes, a large assertion/blocking-thread test driver, unconditionally.

Move proof-only state, APIs, calls and argument construction into the test overlay. Keep the real pending queue and a fixed runtime deadline, production observer/account mapping, and setup guard ownership. Remove unused scratch slots/probes. Any proposed diagnostic production API needs an explicit inventory/contract amendment and review; this review grants none. Regenerate both hashes/tree identities while preserving exact reconstruction of the accepted evidence tree.

## R2 — Make the clean acquisition/identity gate executable (blocking)

reproduce.sh:24–40 clones the moving default HEAD when DEST is missing, but never checks out BASE; fetching BASE when absent also does not select it. The tested negative behavior is correct for an existing wrong-HEAD checkout, but the advertised fresh-destination command cannot acquire its own required input reliably.

For a newly created destination, fetch the immutable public commit and explicitly detach at it. Preserve refusal for existing dirty/untracked/wrong-HEAD checkouts. Verify runtime and optional overlay SHA-256 before mutation, and verify the complete expected tree after application (including path/mode/deletion changes and rejecting unexpected artifacts except explicitly handled patch backups). Currently line 54 merely prints a runtime hash after application; it checks neither expected patch hash nor either tree hash. A pristine manually prepared input can reproduce the artifact, as verified above, but that is not the promised self-checking CI recipe.

Ship the executable scratch-consumer setup and graph assertions as part of the artifact gate. scratch-patch.toml consists of commented examples using $TREE, not an executable Cargo patch table. Capture resolved cargo metadata/package IDs and assert all 19 upstream-source names resolve to the one constructed closure, no old moq git identity survives through iroh-live/vendor paths, and the sole moq-webrtc path is the unmodified vendored ingest tree. Preserve/check the scratch lock and source identities. The current offline metadata attempt failed on gloo-timers; prose about an uncommitted /tmp lock and a successful check is not independently rerunnable graph evidence. Run this gate from clean inputs without author object stores or pre-existing /tmp consumers; no fork publication is needed.

## R3 — Reconcile Iroh version qualification explicitly (blocking)

This is not a silent dependency update introduced by b11231f4. git provenance shows registry iroh 1.5.0 already in the initial relay lock at 26e74f41d6b3c5e8af4766a7d5f2e8dae2407ced (2026-11-20). The relay lock blob is identical at accepted architecture eb88c59b and reviewed b11231f4: c7974a2a3b71f82810e5ff86c4149c23a23edf2c. The manifest's 1.4.1 is a caret constraint, not the resolved version.

Nevertheless proposal Packaging, runtime inventory and the accepted architecture explicitly say Iroh stays 1.4.1. artifact.md's explanation and scratch template do not amend or requalify that contract. Prefer an explicit correction retaining existing 1.5.0, documenting which accepted Iroh evidence actually ran against that resolved version and qualifying the final closure against it. If that evidence cannot be established, run only the focused loopback Iroh compatibility regression on the resolved closure. Alternatively restore the agreed 1.4.1 scope in the scratch qualification with its explicit lock and checks. Do not silently downgrade unrelated production state or assume caret compatibility establishes transport behavior.

## R4 — Validate the final stripped artifact, not only the old evidence tree (blocking)

The two cargo check successes remain builder-reported. No focused regression execution for the constructed artifact is recorded, and the retained fixtures were not recompiled in this construction. The last test_transport restoration was after the feature-off check. It is plausibly outside that lib build, but needs coverage at the final artifact identity.

Minimum gate after R1–R3: clean feature-off moq-net lib check with async only; integrated scratch relay compile on the verified graph; compile retained fixtures only in the opt-in scratch tree; execute focused existing regressions across the newly stripped seams (real scripted send Err releases once, pending queue deadline/replacement, pull gate/writer conservation, and setup guard lifetime). Tie commands, features, exact source/lock hashes and exit results to the final artifact. Exercise runtime defaults with the diagnostic controls absent; a run that merely restores the old overlay and its global controls cannot alone qualify their removal. Reuse existing cases/observers or small adaptations, not a new research matrix. If R3 needs Iroh compatibility evidence, use the established loopback transport case, not public-network expansion.

The accepted finite hook feasibility remains accepted. Product owner_book buckets, export/snapshot implementation and later full product acceptance are not demanded as prerequisites to this artifact review. Conversely, passing this artifact gate will not accept them automatically.

Validation boundary: source/application and shell-negative checks only; no Cargo build, heavy remote work or runtime matrix executed by this reviewer. Review documentation and an additive bead comment are the only repository/tracker changes.
