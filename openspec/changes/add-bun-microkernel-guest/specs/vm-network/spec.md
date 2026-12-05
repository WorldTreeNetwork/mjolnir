## ADDED Requirements

### Requirement: Mjolnir prepares host TAPs ahead of VM boot

Mjolnir SHALL maintain a bounded, configurable stock of fresh TAP interfaces.
Idle TAPs SHALL be down, with proxy ARP enabled and no guest route. Checkout
SHALL give exactly one VM the interface under its deterministic name and add
its guest /32 route. This applies to callers of `Network.create_tap/1`,
including the bun-microkernel boot path.

#### Scenario: A burst consumes all prepared TAPs

- WHEN a VM requests networking and all slots have been claimed
- THEN Mjolnir creates a TAP on demand and replenishes the stock asynchronously
- AND the VM keeps its usual interface name, IP and MAC for recovery and restore.

#### Scenario: Teardown or a failed checkout

- WHEN a VM releases a TAP or its route setup fails
- THEN Mjolnir removes the device it acquired
- AND an interface assigned to another VM remains intact.

#### Scenario: Disable pooling

- GIVEN a controller configured with `MJOLNIR_TAP_POOL_SIZE=0`
- WHEN it starts
- THEN it clears its leftover idle TAPs and provisions new VM interfaces on demand.
