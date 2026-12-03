# Full CI not confirmed, 2026-12-03

No artifact-invalidating blocker from the VM review. The parent is correcting the 33-byte/32-byte self-test path locally. That edit does not change the runtime and does not interrupt CI.

This channel cannot reach Framework. One attempt each timed out: `dorje@100.121.90.25`, `dorje@10.43.1.243`, and `dorje@192.168.0.108`. The three accepted logs and the installed `run_virtiofsd_qemu/__init__.py` were not copied. Expected hashes from `2d672d37`, still unchecked against the host files:

| log | SHA-256 |
|---|---|
| `/tmp/moq-nix-store/ci-allshare-launcher.log` | `d50b0f7fffa70f4a0b27c781e1a013fc08e0f64676d4fce310d808796a6b7478` |
| `/tmp/moq-nix-store/ci-allshare-startup.log` | `c493afbedaf818401776f91dbe4a7111b392663a759ce307c77c07e90cd86957` |
| `/tmp/moq-nix-store/ci-allshare-vm.log` | `95d06ed0c431c857e459d2e1f4cc7228732a5c8e6ac04ea2c71007f8842cc3c6` |

The last command that did connect printed `CLAIMED` and then exited 1. It had written `/tmp/mj132-slot-held` and had not yet been seen to start `moq-allshare-full`. No later session observed `docker ps`, `/tmp/moq-allshare-full.status`, or `ci-allshare-full.log`. An open SSH session was not established after that, so this note does not claim the full CI job is running.

On the next live connection, read the slot file and `docker ps -a --filter name=^/moq-allshare-full$` before starting anything. If the container is absent and only the held marker remains, the strict run is still authorized on the same `7bdae500` tree plus 0003 and 0005. Do not remove erigon or Kurtosis containers. Do not rerun the VM check.
