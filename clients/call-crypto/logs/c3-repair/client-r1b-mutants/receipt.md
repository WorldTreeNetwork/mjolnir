# R1 (07711e22) mutation receipt

Command: `node --test --test-timeout=5000 call/session.test.ts page/ports.test.ts` (cwd clients/call-crypto). Each row's exact diff is `<id>.diff`, its complete raw output `<id>.log`.

| id | file | mutant | result | raw status | failing tests |
|---|---|---|---|---|---|
| M01 | call/session.ts | outer dial fence removed in #join | KILLED | rc=1 tests=59 pass=57 fail=2 cancelled=0 | R1b: dial resolves, Leave queued in the next microtask: no feed, no publisher, transport closed, join false; R1b: replacement (old leaves, new joins) in the microtask after the old dial resolved |
| M02 | call/session.ts | outer dial fence removed in #reconnect | KILLED | rc=1 tests=59 pass=58 fail=1 cancelled=0 | R1b: reconnect dial resolves, Leave in the next microtask: reconnect false, no new feed, new transport closed |
| M03 | call/session.ts | closed-root guard removed from #startPublishing | KILLED | rc=1 tests=59 pass=58 fail=0 cancelled=1 | R1b: a re-entrant Leave from the 'connected' state callback: the publisher factory is never invoked |
| M04 | call/session.ts | join() checks #joined (set before publishing) before #joining | KILLED | rc=1 tests=59 pass=57 fail=2 cancelled=0 | R1: concurrent joins coalesce into one dial; leave is irreversible and idempotent; R1b: join() during the publisher phase shares the PENDING join, not an early true |
| M04b | call/session.ts | #joined set before publisher is ready | KILLED | rc=1 tests=59 pass=57 fail=1 cancelled=1 | R1b: a publisher factory failure is a failed join (never true); a later join retries; R1b: reconnect during a pending join shares the join instead of dialing |
| M05 | call/session.ts | publisher failure no longer fails join | KILLED | rc=1 tests=59 pass=55 fail=4 cancelled=0 | R1b: a publisher factory failure is a failed join (never true); a later join retries; R1b: a rejected publisher factory has its attempt closed: partial registrations released, no field kept; R1b: join() during the publisher phase shares the PENDING join, not an early true; ports: a rejected start (not Leave) retires the bridge and closes the Broadcast; join is false |
| M06 | call/session.ts | reconnect before join boundary refuses instead of sharing | KILLED | rc=1 tests=59 pass=58 fail=1 cancelled=0 | R1b: reconnect during a pending join shares the join instead of dialing |
| M07 | call/session.ts | rejected reader factory: attempt not closed | KILLED | rc=1 tests=59 pass=57 fail=2 cancelled=0 | R1b: a rejected reader factory closes its attempt (a DecryptBridge built before a throwing Player is closed); ports: a throwing Player constructor closes the DecryptBridge already built for that reader |
| M08 | call/session.ts | rejected publisher factory: attempt not closed | KILLED | rc=1 tests=59 pass=57 fail=2 cancelled=0 | R1b: a rejected publisher factory has its attempt closed: partial registrations released, no field kept; ports: a rejected start (not Leave) retires the bridge and closes the Broadcast; join is false |
| M09 | call/session.ts | video factory throw: slot life not closed | KILLED | rc=1 tests=59 pass=57 fail=2 cancelled=0 | R1b: a video Encoder constructor throw after Capture closes the Capture and stops the track; ports: a video Encoder constructor throw closes the Capture and stops the track |
| M10 | call/session.ts | audio factory throw: life not closed | KILLED | rc=1 tests=59 pass=57 fail=2 cancelled=0 | R1b: an audio Encoder constructor throw after Capture closes the Capture and stops the track; ports: an audio Encoder constructor throw closes the Capture and stops the track |
| M11 | call/session.ts | publisher onFailed not fenced by its generation | KILLED | rc=1 tests=59 pass=58 fail=1 cancelled=0 | R1b: a publisher whose failure-listener disposer is ineffective still cannot report after its generation ended |
| M12 | call/session.ts | Attempt.fence does not check | KILLED | rc=1 tests=59 pass=57 fail=2 cancelled=0 | R1b: Attempt.check throws Cancelled once closed; fence makes a direct callback inert; ports: a remote reader's compound release survives throwing closes; its interval and canvas callbacks stop |
| M13 | call/session.ts | Attempt.check is a no-op | KILLED | rc=1 tests=59 pass=56 fail=3 cancelled=0 | R1b: Attempt.check throws Cancelled once closed; fence makes a direct callback inert; ports: Leave during Credential.path: the late path allocates no Generation, Broadcast or EncryptBridge; ports: Leave during a remote reader's Credential.path: no DecryptBridge, Player, canvas, interval or remoteCanvas |
| M14 | call/session.ts | late publisher: field written even when attempt closed | KILLED | rc=1 tests=59 pass=58 fail=1 cancelled=0 | R1b: a non-compliant factory resolving after Leave leaves no publisher field behind |
| M15 | page/ports.ts | reader: no check after Credential.path | KILLED | rc=1 tests=59 pass=58 fail=1 cancelled=0 | ports: Leave during a remote reader's Credential.path: no DecryptBridge, Player, canvas, interval or remoteCanvas |
| M16 | page/ports.ts | publisher: no check after Credential.path | KILLED | rc=1 tests=59 pass=58 fail=1 cancelled=0 | ports: Leave during Credential.path: the late path allocates no Generation, Broadcast or EncryptBridge |
| M17 | page/ports.ts | publisher: retire registered AFTER await start | KILLED | rc=1 tests=59 pass=57 fail=1 cancelled=1 | ports: Leave during a pending EncryptBridge.start retires (waking start) BEFORE transports close; Broadcast closes after; ports: a rejected start (not Leave) retires the bridge and closes the Broadcast; join is false |
| M18 | page/ports.ts | reader: DecryptBridge not owned | KILLED | rc=1 tests=59 pass=57 fail=2 cancelled=0 | ports: a remote reader's compound release survives throwing closes; its interval and canvas callbacks stop; ports: a throwing Player constructor closes the DecryptBridge already built for that reader |
| M19 | page/ports.ts | rendition: Capture not owned | KILLED | rc=1 tests=59 pass=56 fail=3 cancelled=0 | ports: a throwing Encoder.close still closes the Capture and stops the track; H.264 is the only video codec; ports: a video Encoder constructor throw closes the Capture and stops the track; ports: an audio Encoder constructor throw closes the Capture and stops the track |
| M20 | page/ports.ts | EncryptBridge report not fenced | SURVIVED | rc=0 tests=59 pass=59 fail=0 cancelled=0 |  |
| M21 | page/ports.ts | stats interval callback not fenced | KILLED | rc=1 tests=59 pass=58 fail=1 cancelled=0 | ports: a remote reader's compound release survives throwing closes; its interval and canvas callbacks stop |
| M22 | page/ports.ts | remoteCanvas show not fenced | SURVIVED | rc=0 tests=59 pass=59 fail=0 cancelled=0 |  |
| M23 | page/ports.ts | Broadcast closed without waiting for retirement | KILLED | rc=1 tests=59 pass=58 fail=1 cancelled=0 | ports: a rejected start (not Leave) retires the bridge and closes the Broadcast; join is false |
| M24 | page/ports.ts | Signal subscriptions not fenced | SURVIVED | rc=0 tests=59 pass=59 fail=0 cancelled=0 |  |
| M25 | page/ports.ts | rendition: Encoder not owned | KILLED | rc=1 tests=59 pass=58 fail=1 cancelled=0 | ports: a throwing Encoder.close still closes the Capture and stops the track; H.264 is the only video codec |
| M26 | page/ports.ts | reader: Player not owned | KILLED | rc=1 tests=59 pass=58 fail=1 cancelled=0 | ports: a remote reader's compound release survives throwing closes; its interval and canvas callbacks stop |

## Survivors (3 of 27), the exact conditions under which each is unobservable

Not claimed as broad equivalence. Each fence is defense in depth behind another mechanism, and each
survivor is observable if that other mechanism fails.

- **M20 (EncryptBridge report unfenced in page/ports.ts).** After the attempt ends, the core's
  `life.adopt(pub.onFailed(...))` disposer has removed the listener, and the core's own
  `!life.closed` check (M11, now killed with an ineffective-disposer port) stops emission. The
  mutant still mutates the adapter's local `failed` flag after the end. No event is reported.
- **M22 (remoteCanvas show unfenced).** The show runs synchronously after `at.check()` with no await
  between them. The attempt can only close in that window through a re-entrant constructor
  callback, which these stubs do not exercise. Not claimed for a Player constructor that
  synchronously re-enters the session.
- **M24 (encoder Signal subscriptions unfenced).** The core adopts each `onCatalog`/`onError`
  disposer into the slot life. Media availability is also fenced by attempt id (VideoAvailability /
  AudioAvailability) and by the closed root. Observable only if a Signal ignored unsubscribe AND the
  attempt-id fence failed.

Prior receipts (client-r1-r3-mutants.log, 14/15 summary) recorded only KILLED/SURVIVED and are
superseded for R1 by this receipt. In particular the earlier "late publisher not fenced" survivor
retained a retired publisher reference. Here M14 is killed (no publisher field and no self-reader
factory call for an ended generation).
