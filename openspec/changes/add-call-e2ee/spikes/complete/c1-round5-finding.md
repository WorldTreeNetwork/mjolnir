# C1 review-4 repairs (2026-12-01)

Parent implementation of G1/G2 from review `674b9c1d`; fresh review still owed.

- `track()` keeps its optional time for uncharged first starts and refusals. Consuming a `resubscribe` grant requires `now`; omission throws before any state/clock/grant mutation. Actual delayed time is charged once.
- Scope fields are read once into a snapshot, then validated and frozen. Accessor changes cannot replace a validated primitive.
- G3 is documented: `track` after exhaustion directs the caller to `retryTrack`, even when the reported time has passed.
- The table helper supplies the current simulated clock for its immediate starts. Dedicated G1 verifies omission refusal and the delayed 50000 ms trace with a maximum six charged starts in the minute.
- Randomized charged starts advance 1–5000 ms, assert omitted-time refusal without mutation, then start at the actual time. Stale track failures use a clock 1000 ms later to expose accidental clock advancement. Existing reach assertions are unchanged.

Node and Bun: 109 passed, zero failed each. Strict TypeScript passed using the existing `packages/log/node_modules/@types` node types. An initial tsc invocation without that type root failed to resolve Node types; this was a command configuration error, not a passing run.

Red controls: both new G1/G2 cases fail on the unchanged pre-repair policy. Removing only the charged-start time guard from the repaired policy causes the randomized tests to fail. Logs are adjacent under `logs/c1-round5-*`.

No C2 integration, encryption, network, deployment, or node closure is claimed.
