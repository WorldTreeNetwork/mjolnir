# Rollout record

Deployed 2026-12-31. The record of both controller deploys of that day is [`../archive/2026-12-31-add-registry-complete-load/rollout.md`](../archive/2026-12-31-add-registry-complete-load/rollout.md).

## R5 — day-after check, 2027-01-01

Read the production `mjolnir.service` journal across controller invocations from 2026-12-31 14:49:00 through 2027-01-01 15:05:09 UTC. Each row pairs a `Deploy.Runtime: replaced` record with the decision for that app and displaced VM. Times are the controller's UTC timestamps.

| Replaced (UTC) | App | Displaced VM | Replacement VM | Decision (UTC) |
| --- | --- | --- | --- | --- |
| Dec 31 15:54:40.287 | identikey-website | `MUfMg6Jv4iJMrUYenv9qzW` | `WfwwUnFNNdktTivzQERp7X` | 15:54:41.318 stopped |
| Dec 31 16:03:34.410 | taskmaster | `HMdKh2XodEuZgoyr3etEuH` | `CmQhA8TN1RHu4A7zsvUr37` | 16:03:35.311 stopped |
| Jan 1 07:37:50.378 | hypersigil-api | `GDnLb63U4wH16Fd4FhwVJw` | `T5mA95w1dsVD7ESc5CE4qV` | 07:37:52.016 stopped |

Every displacement had a matching `stopped` decision. None required a separate VM inspection under R5. The rollout plan's registry check found zero lines matching `Deploy[.]Registry (skipping|could not list)|Deploy[.]Registry: load incomplete` over the same interval. Both `mjolnir.service` and `mjolnir-gateway.service` were active and running. R5 passed. All production checks were read-only.
