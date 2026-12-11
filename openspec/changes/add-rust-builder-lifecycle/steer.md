# steer add-rust-builder-lifecycle

Recorded by the orchestrator under the root campaign grant.

## Decided

- Restart policy: `:never`; an owner request resumes the builder after a host reboot. A BEAM restart may reattach an existing guest. (orchestrator)
- No automatic idle park in v1. Direct sessions are not reliably observed. Keep explicit stop/start and running admission limits; remove the idle timer requirement and task group rather than introducing new activity hooks. (orchestrator)
- Disk budget is measured admission control, not a hard cap. Do not enable host-wide qgroups. Unknown/stale measurements need an explicit bounded policy in the amended contract; do not claim this prevents ENOSPC during a running build. (orchestrator)
- Busy requests are refused without a queue. Requests beyond size maxima are refused rather than clamped. (orchestrator)
- Existing authorized generic VM actions remain available and builder views must reconcile their outcomes. Restore and name-reuse behavior must be unambiguous. (orchestrator)
- Deadline recovery may force VM termination/reboot as a last resort. Persist a fencing/recovery intent before termination, and admit no successor lease until the old execution is proven stopped. A timeout outcome or transient missing GenServer alone is not proof of process death. (orchestrator)
- Retain the proposed configurable CPU/RAM/count/disk/time values as initial defaults with the feature disabled until validation; these are not a verified capacity claim. Admission across different builder names must be atomic. (orchestrator)
- Test destructive crash scenarios only on a dedicated test instance with no unrelated workloads. The current agent host is macOS; do not assume it can directly run Linux KVM/BTRFS experiments. Inspect available authorized development infrastructure and report any missing prerequisite. Never kill a shared production BEAM for a spike. (orchestrator)

## Preparation

The draft is not independently accepted. Reconcile proposal, design, delta, tasks and ADR with these decisions, then obtain fresh independent Astra review. The recorded campaign grant permits change to activate this dependency-ready node; review and spike requirements remain gates before implementation. No additional user activation is needed inside the existing scope.

Avoid adding a blanket new approval requirement for reversible validation or deployment already authorized by the campaign. Shared production interruption and irreversible actions remain outside the grant. Source sync, build execution and artifacts remain downstream in fj6y.3; toolchain profile remains fj6y.2.
