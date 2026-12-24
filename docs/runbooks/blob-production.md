# Edgebox publication readiness

Resume from this file and `bd show mjolnir-weew` in Mjolnir. The owner
approved small writes to the isolated managed bucket. Leave the guest
bucket alone. Keep the current public image live. The offline owner
identity is pending. Never generate production keys on the server or a
connected build runner. No public cutover or private access in this phase.

## Work in order

1. **Storage (.8)**. Exercise listing and versioned writes with the scoped
   managed key. A missing GET returned 403 and conditional PUT returned 501.
   Require exact verified versions for both bytes and index. Prove behavior
   under interrupted writes, conflicting versions, missing keys and retries.
   Preserve the existing guest path. Qualify small fixtures in isolation.
2. **Identity (.9 and .10)**. Supply offline commands for separate owner and
   delegate generation, signed initial authority, rotation, removal and
   emergency recovery. Test with throwaway keys. Keep private inputs out
   of arguments and output. Bind CI to edgebox-image and only upload,
   release and head. Renew weekly for 90 days. Expired aliases return 503.
3. **Dependency review (.11 and .12)**. Recheck the locked graphs, fix
   compatible vulnerabilities and record remaining upstream constraints.
   Keep private routes disabled pending profile and transport adoption.
4. **Operations (.8 to .10)**. Consolidate startup, authority, backup,
   recovery and rollback instructions. Run focused tests and signed
   release integration. Stage only verified builds with no public bind.
   Record evidence and remaining gates in Beads and push completed changes.
5. **Later hardware work (.13 to .17)**. Test real Edgebox connections,
   SSD pressure, power loss, repair across independent nodes and the
   economics of erasure coding. Keep B2 canonical until those drills pass.

## Starting point

Mjolnir 594c9e85, managed binary 5d0aeba9, Edgebox 1cd0393. The managed
unit runs offline. The existing public route uses the compatibility service.
See the [managed runbook](../../native/mjolnir_blob_managed/README.md),
[verified download guide](../guide/verified-blob-downloads.md) and
[prior qualification](../../openspec/changes/add-blob-publications/evidence/2026-12-23-local.md).
