# Carry tasks

Preparation. Do not check an activation task in this commit.

- [x] Read finalcheck `344b4cb5` and the parent decision on `mjolnir-rurh.4` (2026-12-01 09:09).
- [x] Record runtime versus fixture split, base hash, crate identity, license, rollback.
- [x] Record the production book, refill, debt, session enforcement, and snapshot rules from ADR 0021. The fixture Book is not that book.
- [x] Name acceptance tests that reuse accepted proofs. No new wire.
- [x] Ship `apply-evidence.sh` as the reproducible 31-overlay artifact. Do not ship a stripped production patch yet.
- [ ] Parent architecture review of `carry/`. Send-back returns here.
- [ ] Activation only after that accept: private moq rev, product wiring, `NOTICE`, webrtc identity check. Flag stays off by default. No deploy in the same change.

Architecture review of exact `9b9304ea`: send-back, `../reviews/review9b9304ea-architecture-advise.md`. Existing bead `mjolnir-rurh.4` tracks these repairs; accepted scoped hook feasibility is unchanged.

- [ ] C1: specify CI-reproducible immutable carry acceptance before product pin, complete moq source resolution across iroh/vendor, and separate activation/publication/retirement/rollback gates.
- [ ] C2: reconcile outstanding/debt/late-settlement lifetime, retained token count/byte bounds and overflow policy; export cannot erase accounting.
- [ ] C3: explicitly inherit the parent's complete bounded export contract, including snapshot identity, partial-batch semantics and failure accounting.
