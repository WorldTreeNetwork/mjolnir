# site-certs

Delta of `add-certificate-handover`. **Provisional draft, not reviewed.**
The controller stops renewing: the nightly pass, its limit of one
certificate a night and its reinstall of `[[cert]]` entries go, and the
gateway renews every requested name as `add-one-certificate-store`
defines. The changes this capability also needs to requirements that
`add-one-certificate-store` adds or modifies are listed in
[`design.md`](../../design.md), under "Owed to the spec deltas once
add-one-certificate-store is folded", and are not in this file yet.

## REMOVED Requirements

### Requirement: Renewal classifies the host again
<!-- base: ef01aac31e060147a78eaf67c8bc8f3c49cfaf46 openspec/specs/site-certs/spec.md -->
The controller no longer renews. What renews a name is the requirement "Renewal of a requested name does not depend on bindings", which `add-one-certificate-store` adds to this capability, and "One ACME certificate per name" of `gateway-certs`.
