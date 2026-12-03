# All-share run, 2026-12-03

Slot `/tmp/mj132-slot-held` was claimed after the live check at `2026-12-03T07:50:38Z`, once `/tmp/mjC2-slot-taken` was absent. Released `2026-12-03T07:56:38Z`. Container `moq-allshare-vm` is gone. Unrelated containers were left running. No capability, seccomp, or mount change. Full `just ci --all` was not started.

Base `7bdae500f1eb97c392d0e56d9cc895c59fc0b6c5`, clean clone `/tmp/moq-allshare-base`. `flake.lock` SHA-256 `e70a738891cf3e5c3ddd4a44cee5abba8552ec14391aab8dc5dd826b14e012a9`. Seccomp SHA-256 `b14b3e4eaeff6c9f538b32a047a6b1e1548ae5eb24962b83474ab5b6aae76d86`. Patches are the accepted `029996b8` files reviewed at `4cdde56e`.

Two script stops before any VM, both fixed and re-run. `nix build --print-out-paths` prints the python dist output beside `run-virtiofsd-qemu-1.0`. The argv walker also saw QEMU's `create_subprocess_exec`. Preserved logs: `ci-allshare-launcher-two-outputs.log` SHA-256 `f719c04c48145293e0f58d77efc60bc46a91f8a6983f4dadc5e638a588a06610`, `ci-allshare-launcher-two-calls.log` SHA-256 `14855ab9566aa344bca0454ddeecca9f972b65629a503cea9d8675115a2197de`.

Passing run, container status 0:

| log | SHA-256 |
|---|---|
| `ci-allshare-launcher.log` | `d50b0f7fffa70f4a0b27c781e1a013fc08e0f64676d4fce310d808796a6b7478` |
| `ci-allshare-startup.log` | `c493afbedaf818401776f91dbe4a7111b392663a759ce307c77c07e90cd86957` |
| `ci-allshare-vm.log` | `95d06ed0c431c857e459d2e1f4cc7228732a5c8e6ac04ea2c71007f8842cc3c6` |

One derivation `653ql5mjkfdkzbzw97zrr1d6b7k71q38-run-virtiofsd-qemu-1.0.drv`, build status 0. Binary `b46a452f284353694b16406e5238c80e6ba95f33a8f1a5cb14ad10914b7de4e7`. Installed argv covers nix-store readonly `always`, xchg writeback `auto`, and shared writeback `auto`. Each socket accepted a client while the process was alive (`HELD_OK` for all three). `STARTUP_STATUS 0`.

`VM_STATUS 0` at `2026-12-03T07:56:06Z`. The NixOS test finished ten subtests, including carrier-less TAP, host forwarding, guest isolation, spoofed reply, registration user, IPv4-only uplink, locked-memory budget, cache drop between jobs, memory kill, and Nix/mbx storage across restart. That is the guest assertions, not daemon startup alone. U1 stays open. This is not full CI and not upstream publication.
