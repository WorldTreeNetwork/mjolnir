## ADDED Requirements

### Requirement: A builder is an owner-scoped named record bound to one VM
The system SHALL keep a durable builder record keyed by owner and name, bound to exactly one VM id for the record's whole life. `PUT /api/builders/:name` SHALL create the builder when the owner has none of that name, and otherwise SHALL return the existing builder without creating a second VM. An effective name binding SHALL be unique per owner; disposed and name-conflicted records SHALL retain original names without holding that binding. The VM id SHALL be recorded before the VM is spawned. Builder routes SHALL answer `404 builders_disabled` unless the host has enabled builders.

#### Scenario: First request creates a builder
- GIVEN builders are enabled and the caller owns no builder named `desktop`
- WHEN the caller sends `PUT /api/builders/desktop`
- THEN the response is `201` with the builder name, a VM id, the origin and the size
- AND a VM with that id is owned by the caller

#### Scenario: The same request again returns the same builder
- GIVEN the caller owns a running builder `desktop` bound to VM `V`
- WHEN the caller sends `PUT /api/builders/desktop` again
- THEN the response is `200` and names VM `V`
- AND no second VM exists

#### Scenario: Two owners use the same name
- GIVEN owner A has a builder `desktop`
- WHEN owner B sends `PUT /api/builders/desktop`
- THEN owner B gets a new builder bound to a different VM
- AND owner A's builder is unchanged

#### Scenario: A create cut short is finished by the next request
- GIVEN a builder record exists with a VM id and no VM, rootfs or trash entry for that id
- AND the record is older than the boot timeout
- WHEN the owner sends `PUT /api/builders/:name`
- THEN a VM is spawned with the recorded VM id
- AND no second builder record exists

#### Scenario: Builders are off
- GIVEN the host has not enabled builders
- WHEN any caller sends a request under `/api/builders`
- THEN the response is `404` with error `builders_disabled`

### Requirement: A builder is cloned from an OS base or a toolchain snapshot
A builder's origin SHALL be either a declared OS base, resolved to a pin that is recorded, or a filesystem snapshot the caller may read. The system SHALL NOT add a base-image catalog entry for a toolchain. The origin SHALL be used once, to clone the builder's rootfs, and an existing builder SHALL NOT change when its base alias moves or its snapshot is replaced or deleted. A request naming both a base and a snapshot, or a memory snapshot, SHALL be refused. A request for an existing builder with a different origin or size SHALL be refused with `409 builder_exists_different` and SHALL NOT change the builder.

#### Scenario: Created from a toolchain snapshot
- GIVEN a filesystem snapshot `rust-tauri` the caller may read
- WHEN the caller creates a builder with `toolchain` set to `rust-tauri`
- THEN the builder's rootfs is a clone of that snapshot
- AND the base-image catalog lists no new entry

#### Scenario: Created from an alias records the pin
- GIVEN the alias `ubuntu-24.04` resolves to a pin
- WHEN the caller creates a builder with that base
- THEN the builder's origin records the alias and the pin

#### Scenario: The alias moves afterwards
- GIVEN a builder created from an alias
- WHEN the alias is rebuilt to a new pin
- THEN the builder's rootfs and recorded pin are unchanged

#### Scenario: A snapshot the caller cannot read
- GIVEN a snapshot owned by another owner
- WHEN the caller names it as `toolchain`
- THEN the request is refused as for a snapshot that does not exist
- AND no builder is created

#### Scenario: Different size on an existing builder
- GIVEN a builder `desktop` with 8192 MB
- WHEN the owner sends `PUT /api/builders/desktop` with `memory_mb` 16384
- THEN the response is `409 builder_exists_different` and states 8192 MB
- AND the builder still has 8192 MB

### Requirement: Builder access is VM ownership
Builder routes SHALL require the existing VM scopes: `vms:spawn` to create, start and restore, `vms:read` to list and read, `vms:stop` to stop and dispose. A builder name SHALL be resolved only among the caller's own builders, so another owner's builder SHALL answer `404` exactly as a name that does not exist. The operator principal SHALL name an owner with `X-Owner-Id` and SHALL be refused without it. The builder's VM SHALL be owned by the builder's owner, so the existing VM routes apply their existing owner rule to it.

#### Scenario: Another owner reads the builder
- GIVEN owner A has a builder `desktop`
- WHEN owner B sends `GET /api/builders/desktop`
- THEN the response is `404`
- AND it is identical to the response for a name nobody uses

#### Scenario: Another owner execs in the builder's VM
- GIVEN owner A's builder is bound to VM `V`
- WHEN owner B sends `POST /api/vms/V/exec`
- THEN the response is `404`

#### Scenario: Missing scope
- GIVEN a token without `vms:stop`
- WHEN its holder sends `POST /api/builders/desktop/stop`
- THEN the response is `403 insufficient_scope`

#### Scenario: Operator without an owner
- GIVEN a request on the operator socket with no `X-Owner-Id`
- WHEN it sends `PUT /api/builders/desktop`
- THEN the response is `400 owner_required`
- AND no builder is created

### Requirement: Builder resources are bounded by host config
A builder's vCPUs and memory SHALL default to and be limited by host config, and a request above a maximum SHALL be refused with `422` naming the maximum. An owner SHALL have at most `builder_max_per_owner` builders that are not disposed. Builder-route admissions SHALL respect `builder_max_running`, counting starting/unknown reservations; the bound SHALL refuse create and start and SHALL NOT stop a running builder. Authorized generic VM operations may exceed that limit; subsequent builder admission SHALL observe and refuse excess without eviction. A builder SHALL be spawned with no extra host mounts, no published ports and restart policy `:never`, and a request SHALL NOT be able to set those. Each refusal SHALL name the bound and its value. Checks and durable reservations across different names and owners SHALL be atomic in one coordinator; starting/unresolved reservations SHALL consume capacity. Defaults are unverified and the feature SHALL initially be disabled.

#### Scenario: Memory above the maximum
- GIVEN `builder_max_memory_mb` is 16384
- WHEN the caller creates a builder with `memory_mb` 65536
- THEN the response is `422` and names 16384
- AND no builder is created

#### Scenario: One builder too many for the owner
- GIVEN `builder_max_per_owner` is 2 and the owner has two builders
- WHEN the owner creates a third
- THEN the response is `409` and names `builder_max_per_owner` and 2

#### Scenario: The host is full
- GIVEN `builder_max_running` builders are running
- WHEN an owner starts a stopped builder
- THEN the response is `409` and names `builder_max_running`
- AND the builder stays stopped with its workspace intact
- AND no running builder is stopped

#### Scenario: A request cannot add a host mount
- GIVEN a create request whose body includes `extra_mounts`
- WHEN the builder is created
- THEN the builder's VM has no extra mounts

### Requirement: The workspace is the builder's rootfs and lasts as long as the builder
All builder state SHALL live in the rootfs subvolume of the builder's VM. That subvolume SHALL be kept, with the same VM id, across stop, start, an orchestrator restart, a host reboot and a hypervisor crash. No timer SHALL delete it or anything in it. The CI lease SHALL NOT reclaim a builder's VM.

#### Scenario: Orchestrator restart
- GIVEN a running builder with a file in its workspace
- WHEN the Elixir service restarts
- THEN the builder is running with the same VM id
- AND the guest's uptime is unbroken
- AND the file is present

#### Scenario: Host reboot
- GIVEN a running builder with a file in its workspace
- WHEN the host reboots
- THEN the builder reports `stopped`
- AND it is not booted until its owner asks
- AND after `PUT /api/builders/:name` the builder is running with the same VM id and the file is present

#### Scenario: An idle builder outlives the CI lease
- GIVEN a builder with no API activity for longer than `ci_lease_seconds`
- WHEN the CI lease sweep runs
- THEN the builder's VM is not stopped
- AND its rootfs is not in `@trash`

### Requirement: Stop parks the builder and start resumes it
`POST /api/builders/:name/stop` SHALL tear down the builder's hypervisor and release its memory while keeping the rootfs subvolume, the VM id and the builder record. The stopped intent SHALL be durable before the hypervisor is stopped. A stopped builder SHALL NOT be booted by the orchestrator on its own. `POST /api/builders/:name/start`, and `PUT /api/builders/:name` on a stopped builder, SHALL resume the same VM from that rootfs through the existing resume path. Stop SHALL be refused with `409 builder_busy` while a build lease is open, unless `force` is set.

#### Scenario: Stop keeps the workspace
- GIVEN a running builder with a file in its workspace
- WHEN the owner stops it
- THEN the builder reports `stopped`
- AND no hypervisor process runs for its VM
- AND its rootfs subvolume is under `@vms/`, not `@trash`

#### Scenario: Start resumes the same VM
- GIVEN a stopped builder bound to VM `V`
- WHEN the owner starts it
- THEN the builder reports `running` with VM `V`
- AND the file written before the stop is present

#### Scenario: A stopped builder stays stopped across a restart
- GIVEN a stopped builder
- WHEN the Elixir service restarts
- THEN the builder is not booted

#### Scenario: The orchestrator dies during a stop
- GIVEN a stop has recorded the stopped intent and the hypervisor is still alive
- WHEN the Elixir service restarts
- THEN the hypervisor is stopped
- AND the builder reports `stopped` with its rootfs under `@vms/`

#### Scenario: Stop while a build runs
- GIVEN a builder with an open build lease
- WHEN the owner stops it without `force`
- THEN the response is `409 builder_busy` and names the build id
- AND the builder is still running

#### Scenario: Forced stop while a build runs
- GIVEN a builder with an open build lease
- WHEN the owner stops it with `force`
- THEN the lease is closed with outcome `interrupted`
- AND the builder reports `stopped`

### Requirement: One build lease per builder
The system SHALL grant at most one open build lease per builder, and only while the builder is running. A lease SHALL carry a server-issued build id, the caller's request id, the holder, the time acquired, a deadline, and the VM boot it was taken on. A request with a different request id while a lease is open SHALL be refused with `builder_busy`, naming the open build id and when it was acquired, and SHALL NOT be queued. A request with the open lease's request id SHALL return that lease. A request with the request id of a closed lease in history SHALL return that lease and its outcome and SHALL NOT open a new one. A lease SHALL close only with a recorded outcome: `succeeded`, `failed`, `cancelled`, `timed_out` or `interrupted`. An uncertain VM observation SHALL fence admission. A lease SHALL close as `interrupted` only after proof old execution is dead; stopped intent or a missing GenServer alone is not proof. Builder status SHALL show the open lease and the most recent closed leases.

#### Scenario: A second build is refused
- GIVEN a builder with an open lease for build `B1`
- WHEN another request with a different request id asks for a lease
- THEN it is refused with `builder_busy` naming `B1` and its acquire time
- AND the lease for `B1` is unchanged

#### Scenario: A reconnecting client gets its own lease back
- GIVEN a builder with an open lease taken with request id `R`
- WHEN a request with request id `R` asks for a lease
- THEN it receives the same build id
- AND no second lease exists

#### Scenario: A client retries after its build finished
- GIVEN a lease taken with request id `R` closed with outcome `succeeded`
- WHEN a request with request id `R` asks for a lease
- THEN it receives the closed lease and outcome `succeeded`
- AND no lease is open

#### Scenario: The VM rebooted under a build
- GIVEN an open lease taken on one boot of the builder's VM
- WHEN the VM is booted again
- THEN the lease is closed with outcome `interrupted`
- AND a new request can take a lease

#### Scenario: A stopped builder grants no lease
- GIVEN a stopped builder
- WHEN a request asks for a lease
- THEN it is refused and the response states the builder is stopped

#### Scenario: Status after a disconnect
- GIVEN a build finished while its client was disconnected
- WHEN the owner reads the builder's status
- THEN the status lists that build id with its outcome and times

### Requirement: A lease ends at its deadline
A lease's deadline SHALL be the requested limit capped by `builder_max_build_seconds`. When an open lease passes its deadline the system SHALL first durably fence successors and retain that fence until owned scope/process death is proven. It SHALL terminate the owned VM scope through the existing substrate and only then archive the lease as `timed_out`; recovery errors or service restart SHALL preserve fencing and retry recovery. This SHALL NOT depend on the guest agent answering. The workspace SHALL be kept.

#### Scenario: A wedged build
- GIVEN an open lease and a guest that no longer answers its agent
- WHEN the lease passes its deadline
- THEN the lease is closed with outcome `timed_out`
- AND the VM's hypervisor is killed
- AND the rootfs subvolume is unchanged under `@vms/`
- AND a new request can take a lease once the builder is running

#### Scenario: A limit above the ceiling
- GIVEN `builder_max_build_seconds` is 14400
- WHEN a lease is requested with a limit of 86400
- THEN the lease's deadline is 14400 seconds after it was acquired

### Requirement: Disk use is checked before a build and nothing is deleted
Unknown, failed or older-than-configured-age measurements SHALL refuse lease admission with a retryable measurement-unavailable error and trigger a bounded asynchronous refresh. The system SHALL measure the exclusive bytes of each builder's rootfs off the request path and SHALL record the value and when it was measured. A new lease SHALL be refused, naming the bound, when the last measurement exceeds the builder's disk budget or when free space on the storage root is below `builder_host_free_floor_bytes`. The system SHALL NOT delete workspace content to satisfy either bound. Builder status SHALL show the measured use, its age and the budget.

#### Scenario: Over the budget
- GIVEN a builder whose last measured use exceeds its disk budget
- WHEN a request asks for a lease
- THEN it is refused and names the disk budget and the measured use
- AND no file in the workspace is removed

#### Scenario: The host is nearly full
- GIVEN free space on the storage root is below the floor
- WHEN a request asks for a lease on any builder
- THEN it is refused and names the free-space floor

#### Scenario: Use falls back under the budget
- GIVEN a refused builder whose owner removed files in the guest
- WHEN the next measurement is under the budget
- THEN a request can take a lease

### Requirement: Disposal is recoverable
`DELETE /api/builders/:name` SHALL soft-delete the builder's rootfs to `@trash` through the existing VM teardown, with the record sidecar written whether the builder was running, stopped or failed, under `trash_retention_seconds` and never under the CI retention. It SHALL be refused with `409 builder_busy` while a lease is open unless `force` is set. The response SHALL state when the workspace will be reaped. Until then `POST /api/builders/:name/restore` SHALL bring back the same builder with the same VM id and rootfs, and SHALL NOT boot it unless asked. A disposed builder SHALL NOT count as holding its name. New ensure SHALL allocate a distinct record and VM when reusing it. Restore SHALL require the disposed builder_id, owner and original name; list output SHALL retain disposed ids, and a newer live name SHALL block old restore. After the trash entry is reaped the builder record SHALL be removed.

#### Scenario: Dispose a running builder
- GIVEN a running builder with no open lease
- WHEN its owner disposes it
- THEN the builder reports `disposed` with a reap time
- AND its rootfs is in `@trash` with a record sidecar
- AND no hypervisor process runs for its VM

#### Scenario: Dispose a stopped builder
- GIVEN a stopped builder
- WHEN its owner disposes it
- THEN its rootfs is in `@trash` with a record sidecar

#### Scenario: Restore inside the window
- GIVEN a disposed builder bound to VM `V` whose trash entry has not been reaped
- WHEN its owner restores it
- THEN the builder is bound to VM `V` with its rootfs under `@vms/`
- AND it reports `stopped`
- AND files written before the disposal are present after a start

#### Scenario: Restore after the window
- GIVEN a disposed builder whose trash entry has been reaped
- WHEN its owner restores it
- THEN the response is `404`

#### Scenario: The name was reused
- GIVEN a disposed builder `desktop` and a newer live builder `desktop` of the same owner
- WHEN the owner restores the disposed one
- THEN the response is `409 builder_name_taken`
- AND the live builder is unchanged

#### Scenario: Dispose is interrupted
- GIVEN a disposal has been recorded and the VM is still running
- WHEN the Elixir service restarts
- THEN the disposal is completed
- AND the rootfs is in `@trash`, not deleted

### Requirement: Builder state follows the VM
The state a builder reports SHALL be computed from the VM it is bound to: `starting`, `running`, `stopped`, `failed`, `disposed` or `unprovisioned`, with `recovering` taking precedence while a durable operation or execution fence is unresolved. An action taken through the existing VM routes on a builder's VM SHALL be reflected by the builder routes without a second action, and SHALL settle the lease by the lease rules.

#### Scenario: The owner kills the VM directly
- GIVEN a running builder bound to VM `V` with an open lease
- WHEN the owner sends `DELETE /api/vms/V`
- THEN the builder reports `disposed` with a reap time
- AND the lease is closed with outcome `interrupted`
- AND `POST /api/builders/:name/restore` restores it

#### Scenario: The VM could not be resumed
- GIVEN the orchestrator retired the builder's VM to failed
- WHEN the owner reads the builder
- THEN it reports `failed` and names the VM id
- AND the rootfs subvolume is still under `@vms/`

### Requirement: The CLI reaches the builder lifecycle
`mj builder up <name>` SHALL send the ensure request and print the builder's name, VM id, origin, size and state. `mj builder ls`, `info`, `stop`, `start`, `rm` and `restore` SHALL call the matching routes. `mj builder rm` SHALL print the reap time and the restore command. A refusal SHALL be printed with the bound or build id the server named. `--json` SHALL print the server response.

#### Scenario: Reconnect a day later
- GIVEN the caller ran `mj builder up desktop` yesterday and the builder was explicitly stopped overnight
- WHEN the caller runs `mj builder up desktop`
- THEN it prints the same VM id and state `running`
- AND `mj connect <that id>` opens a shell in the same workspace

#### Scenario: No builders
- GIVEN the caller owns no builder
- WHEN the caller runs `mj builder ls`
- THEN it prints an empty list and names `mj builder up <name>`

#### Scenario: Remove
- GIVEN the caller owns a builder `desktop`
- WHEN the caller runs `mj builder rm desktop`
- THEN it prints when the workspace will be reaped
- AND it prints `mj builder restore desktop --builder-id <disposed-id>`

#### Scenario: Timeout recovery interrupted
- GIVEN recovery intent was persisted but owned VM processes still run
- WHEN the service restarts or VM registration is missing
- THEN no successor lease is admitted until old process death is positively established
- AND an unknown scope observation retains the durable fence

#### Scenario: Concurrent distinct builder admissions
- GIVEN one remaining running slot
- WHEN two owners concurrently start builders with different names
- THEN at most one reserves the slot and the other receives the bound refusal

### Requirement: Unknown builder authority closes admission
Startup SHALL complete a validated full builder inventory before opening any builder admission. Unreadable directory/files, duplicate authority or unresolved quarantine SHALL close the entire builder store with `builder_store_unavailable`; reads SHALL report unavailable rather than absence. Quarantined bytes and a persistent blocking marker SHALL survive restart. Runtime uncertain persistence SHALL close the same gate. No builder creation, lease change, resume or destructive recovery SHALL be authorized from missing authority. Reopening SHALL require explicit operator repair/reload of a complete validated inventory and resolution of every quarantine marker and possible reservation/execution. VM labels SHALL NOT reconstruct authority.

#### Scenario: Corrupt record on restart
- GIVEN a builder has a potentially running build and its authority file is unreadable
- WHEN the service restarts and quarantines that file
- THEN all builder admissions and lease mutations refuse with `builder_store_unavailable`
- AND another ensure cannot recreate its unknown name or reuse its reserved capacity
- AND its VM is neither killed nor trashed due to this uncertainty
- AND deleting the quarantined file alone does not reopen admission on a later restart

### Requirement: Generic restore preserves identity through name reuse
When a generic VM operation restores a disposed builder's rootfs, the system SHALL retain its builder_id and VM association and reconcile the full known-record inventory before name or capacity admission. If a newer live builder holds the old name, the restored record SHALL become `name_conflict`, with no effective name binding, preserving its original name and both workspaces. It SHALL count against owner and live-resource admission, retain death-proof lease fencing, and grant no build lease. Owner list/info SHALL expose the conflict and builder id; owner-authorized info/stop/dispose SHALL accept that id selector. Generic VM operations SHALL remain available. When the name is free, serialized settlement SHALL reacquire it deterministically without another VM. Concurrent ensure SHALL never publish two effective bindings.

#### Scenario: Generic restore after a name was reused
- GIVEN disposed builder A named desktop and newer live builder B named desktop
- WHEN the owner generically restores A's VM from trash
- THEN B retains the effective name desktop and both workspaces are preserved
- AND A is listed by builder_id as name_conflict with its observed VM state
- AND A consumes owner capacity and any live resources consume running capacity
- AND no build lease can be taken on A while it conflicts
- AND the owner can inspect, stop or dispose A explicitly by its builder_id

#### Scenario: Generic restore races ensure
- GIVEN A is disposed and its VM is generically restored
- WHEN ensure of the old name races inventory settlement
- THEN the coordinator either reuses restored A or reserves B and records A as conflict
- AND it never overwrites A or B or publishes two effective name bindings
