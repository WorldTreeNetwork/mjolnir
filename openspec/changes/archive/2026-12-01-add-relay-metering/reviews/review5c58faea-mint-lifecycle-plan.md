# Architecture re-review: mint lifecycle plan at 5c58faea

> **ADVISE:** accept
> **READER:** Codex / gpt-6-astra, fresh user-designated review sub-agent
> **CONTRACT:** `5c58faea326ab0b65f4051bdf86fed29b21bbabb`, `carry/mint-lifecycle-plan.md`

Fresh narrow document review of the two amendments requested by `review44a66c41-mint-lifecycle-plan.md` (review commit `74997e55`). This session did not author the plan. No synthetic spawn identity or cross-family review is claimed. Compared the parent HEAD diff and read the lifecycle plan and prior review; no runtime proof is required for this plan amendment.

## L1 resolved: structural no-kill request phase

The amended paragraph at `carry/mint-lifecycle-plan.md:130` explicitly requires the build worker to spawn without a killing heap cap, claim its name before submitting the Quota request, and retain ownership throughout the outstanding request. The 8 MiB killing backstop is enabled only after an actual reply or death of the monitored Quota ends that request. Timeout cannot kill the pending worker. Thus the plan no longer relies on expected pre-encoding heap growth to preserve ownership.

Read with the existing unlinked-worker and no-timeout request contract, this resolves L1. The prior review's same-resolved-Quota-PID requirement for monitoring and sending remains an implementation obligation: death of a different or replacement PID would not discharge the outstanding request. The lifecycle matrix still makes Quota death fail/exit the old build; the amendment does not authorize encoding a missing reply.

The raw IO child remains separately unlinked and uncapped, retaining its own name through actual call return and descriptor cleanup. A later encoding backstop cannot release that child's outstanding operation.

## Restart-cost wording resolved

The amended paragraph at `carry/mint-lifecycle-plan.md:134` now says supervisor intensity bounds rapid bursts, not lifetime restarts. It acknowledges VM-population/reference-dependent reclamation cost, one stable publication key, bounded live references, and non-instantaneous reclamation. This removes the unsupported lifetime bound without adding another registry.

## Gate and handoff

The narrow architecture plan gate is **accepted** at the contract above, superseding the previous L1 send-back for this plan. Preserve the prior review's single-writer/captured-ref accounting, fixed-name ownership, and absolute-deadline conditions when implementing. No new architecture blockers within the requested amendment scope.

This is not product or runtime acceptance. Existing implementation regression work remains downstream; `.4`, `.4.9`–`.4.14` remain open, including `.4.10`, `.4.11`, and `.4.14`. Historical worst-build uncertainty and existing relay acceptance are unchanged. No source edits, tests, heavy builds, deployment, enablement, activation, issue closure, or subagents.
