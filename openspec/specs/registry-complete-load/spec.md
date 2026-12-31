# registry-complete-load

What is built. Folded from
[`add-registry-complete-load`](../../changes/archive/2026-12-31-add-registry-complete-load/proposal.md)
on 2026-12-31 (node `mjolnir-08hs.31`). "Design" means its
[`design.md`](../../changes/archive/2026-12-31-add-registry-complete-load/design.md).
The conditions under which a previous VM is stopped:
[`gateway-serving-query`](../gateway-serving-query/spec.md). That it is
stopped only after the gateway has applied the new route:
[`gateway-certs`](../gateway-certs/spec.md).

## Purpose

The deploy registry holds one record per app and is read from disk when
it starts. A record that cannot be read is skipped, and the table then
says less than the disk does. A routed deploy could conclude from such a
table that nothing else names its previous VM, and stop a VM that a
skipped record names. A registry whose load was incomplete therefore
answers no write count, and without one no routed deploy stops its
previous VM.

## Requirements

### Requirement: A registry that did not load completely stops no routed previous VM
A deploy registry SHALL record at its start whether every stored record was loaded, and SHALL log when not, with the number of records it skipped. A start whose listing of the stored records failed, for any reason, SHALL count as not loaded completely. While its load was incomplete it SHALL answer no write count, and every routed deploy that displaced another VM and has not already read the write count successfully SHALL send no stop to that VM and SHALL name it to the deployer. A deploy that had read a matching count from an earlier registry process, the answer still waiting for it included, is not recalled. This SHALL last until a start of the registry that loads completely; no write and no read SHALL end it. A registry that loaded completely SHALL answer as before. (Design D1.)

Not covered, each in design D2: a deploy without a routed domain, or with routes disabled, which stops its previous VM without this check; a kept VM, which nothing stops later; what a complete load does not detect.

#### Scenario: A record that was skipped and comes back
- GIVEN apps J and H that share VM A, H with a routed domain, and a registry start that could not load J's record
- AND H is redeployed to VM B, and its route is confirmed
- WHEN the deploy decides
- THEN no stop is sent to A
- AND when the registry restarts and loads J's record, and a publication routes J to A, A still runs

#### Scenario: A complete load, and nothing else names the previous VM
- GIVEN a registry start that loads every record, and an app H with a routed domain on VM A, which no other record and no configured extra names
- WHEN H is redeployed to VM B, its route is confirmed, and every other condition of a stop holds
- THEN A is stopped

#### Scenario: The same deploy beside one record that did not load
- GIVEN the same app and VMs, and a registry start that skipped one unrelated record
- WHEN H is redeployed to VM B and its route is confirmed
- THEN no stop is sent to A

#### Scenario: Nothing during the epoch ends it
- GIVEN a registry whose start skipped a record
- WHEN the app of that record is written again, another app is written, and a record is deleted
- THEN the registry still answers no write count

#### Scenario: A listing that fails
- GIVEN a registry whose listing of its directory fails at its start, with any error, "does not exist" among them
- WHEN a routed deploy displaces a VM
- THEN no stop is sent to that VM

#### Scenario: No records yet
- GIVEN a registry whose directory is absent at its start, is created, and lists empty
- WHEN an app is deployed and then redeployed, routed, and every other condition of a stop holds
- THEN its previous VM is stopped as before

#### Scenario: A count already read
- GIVEN a routed deploy to which a completely loaded registry has answered a matching write count
- WHEN the registry process is restarted and its new load is incomplete
- THEN that deploy's decision goes on with the count it read, and the next deploy's sends no stop

#### Scenario: The registry restarts alone
- GIVEN a routed deploy that has written its row and has not yet read the write count successfully
- WHEN the registry process is restarted
- THEN no stop is sent to the previous VM
