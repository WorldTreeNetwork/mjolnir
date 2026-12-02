# Verification

- [x] Passed 187 gateway tests, including config validation for a QUIC-only listener.
- [x] Staged the release binary with an isolated QUIC port. Both client versions learned their public IPv4 mapping.
- [x] Changed the staged SNI certificate on SIGHUP and verified the new certificate with hostname verification. The process PID stayed the same.
- [x] Verified gateway ownership of UDP 7842 and reading QAD metrics on loopback after production cutover.
- [x] Verified public discovery and six 1 MiB relay messages each with Iroh 1.0.0 and 1.5.0. Removed the staging firewall rule.
