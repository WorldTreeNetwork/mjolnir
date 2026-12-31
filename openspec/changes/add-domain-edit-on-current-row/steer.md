# Steer: add-domain-edit-on-current-row

Decisions of the orchestrator of campaign `mjolnir-08hs`. This change was split out of `add-serialised-vm-stop` (node `mjolnir-08hs.9`) and is node `mjolnir-08hs.28`. The owner may override any of them.

1. (orchestrator) **This change is the registry rule alone and ships before the stop change** (steer 1 of `add-serialised-vm-stop`). Its controller deploy comes after A3 of `remove-elixir-gateway-parser` is recorded.
2. (orchestrator) **The byte comparison with `87eec25f` ends for the files this change edits, on one condition** (steer 5 there). In the commit that lifts the comparison for a file, each condition that file guards has its own test, and the builder's report shows for each a mutant the test catches.
3. (orchestrator) **The order test of this change is the order of the rule's own steps** (row, policy, file, then table and count). The files that hold the stop's order stay under the byte comparison here; the stop-order test belongs to `add-serialised-vm-stop`, where it first asserts the order of `main` and is rewritten when the decision moves.
4. (orchestrator) **A new capability, `app-domain-edit`**, not a third pending delta against `gateway-certs`.
5. (orchestrator) **Each rule is stated once, in `design.md`.** Commit order binds by its invariant (each commit compiles with no new warning against `openspec/changes/remove-elixir-gateway-parser/logs/warnings-4acf8ce9.txt` and passes the gateway, deploy and API suites; a test is migrated in the commit that breaks it). Inventories are not exhaustive; a missing entry is a should-change.
6. (orchestrator) **An adoption that erases the four guest fields is out of scope** and is its own bead.
