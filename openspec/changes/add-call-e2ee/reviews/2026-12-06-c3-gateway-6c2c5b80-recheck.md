# C3 gateway finite configuration recheck

> **Verdict: ACCEPT — finite gateway configuration work complete.**
> Reviewed 6c2c5b809c7ecb8619fd92bd59f6d7fbc847534b against prior recheck 14668f1f.
> No remaining finding within mjolnir-rurh.9.11.1's finite contract. No issue closure performed.

The two prior bypasses are repaired. config.rs:759–784 inspects both parsed route arrays and a single route table for Unix backend or explicit require_tls intent. A malformed `[route]` declaration therefore fails the whole drop-in load rather than disappearing. The check reads parsed fields, not comments or unrelated strings. Presence of require_tls preserves intent even when false or wrongly typed.

config.rs:427–441 and :787–792 classify with trim_start and a case-insensitive prefix, then reject raw surrounding whitespace and non-lowercase prefixes. Trimming is classification only: no normalized socket pathname is admitted. Missing/false TLS cannot divert a recognizable whitespace-prefixed Unix backend into the TCP skip branch.

Fresh focused tests, offline/locked using existing native/target, passed: **56 config, 6 gateway_ingress**. The added repository regression exercises the actual base-plus-drop-in loader across both route shapes, four TLS states and canonical/space/tab prefixes, plus a single table with only require_tls=false.

A disposable Rust probe linked the current cached gateway rlib (gateway sources unchanged since 6c2c5b80). It reran the prior negative probes and added **112 assertions through production load()**: declarations in the actual base file and in gateway.d, table/array, TLS missing/false/true/string, and canonical/space/tab/LF/CR/NBSP/EM SPACE prefixes. Only a canonical array with true succeeds. Separate comment, unrelated-table and unrelated-route-string controls all load successfully without false protected intent. Exact reproducible generator, output and test receipts are in the sibling evidence file.

Original acceptances remain: dot/root/overlong paths reject; ASCII and UTF-8 paths at 100 bytes load and 101 reject; malformed Unix schema/missing fields and numeric backend with TLS intent reject. Invalid TCP and bad-node alias collisions reject in both declaration orders. Source inspection and the passing config suite retain preflight-before-skip ordering, empty-subdomain alias collision rejection, raw pathname validation, and ordinary TCP skip/keep-first behavior.

main.rs, route.rs and ingress tests are unchanged in this repair. The six ingress tests retain the previously accepted transport evidence. On reload, main.rs:2195–2207 continues before installation on load failure, retaining the old table. This is source/model evidence, not live SIGHUP proof. Syntactically invalid TOML remains the explicitly retained legacy skip behavior; this review does not extend the finite schema-intent contract.

**Whole .9.11 remains open:** controller/socket-custody acceptance, actual TLS gateway-to-Bandit sequential/pipelined Linux integration, and the separately tracked .9.11.2 authority contract decision remain outside this verdict. No controller/client/source edits, activation, deployment, Framework/heavy jobs, browser work, subagents or closure. Other workspace files preserved.
