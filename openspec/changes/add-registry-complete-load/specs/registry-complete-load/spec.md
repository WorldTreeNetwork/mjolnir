# registry-complete-load (delta)

First text, 2026-12-31. The rule and its reasons are in [`design.md`](../../design.md), D1; the requirement names the decision and does not restate it. This requirement stood in the delta of `add-serialised-vm-stop` (second text) and moved here with the rule.

## ADDED Requirements

### Requirement: A registry that did not load completely stops no routed previous VM
A deploy registry SHALL record at its start whether every stored record was loaded, and SHALL log when not, with the number of records it skipped. While its load was incomplete it SHALL answer no write count, and every routed deploy that displaced another VM SHALL keep that VM and name it to the deployer. This SHALL last until a start of the registry that loads completely; no write and no read SHALL end it. A registry that loaded completely SHALL answer as before. (Design D1.)

Not covered, each in design D2: an app without a routed domain; a kept VM, which nothing stops later; a stored record changed by something other than the registry.

#### Scenario: A record that was skipped and comes back
- GIVEN apps J and H that share VM A, and a registry start that could not load J's record
- AND H is redeployed to VM B, and its route is confirmed
- WHEN the deploy decides
- THEN A is kept and nothing is sent to it
- AND when the registry restarts and loads J's record, and a publication routes J to A, A still runs

#### Scenario: A complete load after the repair
- GIVEN the same host, J's record repaired, and a registry start that loads every record
- WHEN a routed redeploy of an app whose previous VM nothing else names is confirmed
- THEN that VM is stopped

#### Scenario: Nothing during the epoch ends it
- GIVEN a registry whose start skipped a record
- WHEN the app of that record is written again, another app is written, and a record is deleted
- THEN the registry still answers no write count

#### Scenario: A directory that cannot be listed
- GIVEN a registry whose directory exists and cannot be listed at its start
- WHEN a routed deploy displaces a VM
- THEN that VM is kept

#### Scenario: No records yet
- GIVEN a registry whose directory does not exist or is empty at its start
- WHEN a routed redeploy is confirmed
- THEN its previous VM is stopped as before

#### Scenario: The registry restarts alone
- GIVEN a routed deploy that has written its row and not yet read the write count
- WHEN the registry process is restarted
- THEN the previous VM is kept
