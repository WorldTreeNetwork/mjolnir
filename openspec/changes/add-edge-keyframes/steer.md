# steer add-edge-keyframes

**When.** 2026-12-02
**Depth.** standard

## Decided
- Expand scope to repair upstream full-CI failures locally (user).
  Why: unblock qualification of the prepared upstream ingest package instead of leaving the full-CI gate pending.
- No upstream publication, push, issue, or PR is authorized by this choice.

## Feeds change
Reproduce and repair the named baseline failures in an isolated local checkout, preserving base-versus-port evidence and the prescribed full CI. Do not mask checks or treat isolated passes as a full-CI pass. Serialize heavy Framework work with the active gateway and C2 validation lanes. The accepted local carry remains unchanged unless a separately reviewed change requires it.
