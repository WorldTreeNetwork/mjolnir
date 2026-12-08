# Implementation interfaces (lanes)

Shared contract between the implementation lanes of this change. The design and
spec deltas win on behaviour; this file fixes names and shapes so lanes can land
independently. Change it only through the conductor.

## guest.json (recipe writes, host reads)

Location: `<btrfs_root>/@base/<pin>.guest.json`, a regular file beside the pin's
subvolume `<btrfs_root>/@base/<pin>/`. The alias `@base/bun-microkernel` is a
symlink to the pin directory, and `@base/bun-microkernel.guest.json` is a symlink
to the pin's file. Both are replaced atomically (`ln -sfn` to a temp name, then
`mv -T`). The tree never contains guest.json, so packing copies the tree whole.

```json
{
  "format": 1,
  "kind": "bun-microkernel",
  "pin": "bun-microkernel-1.4.5-20261208",
  "bun_version": "1.4.5",
  "bun_sha256": "<hex of the release zip>",
  "bun_microkernel_commit": "<40-hex>",
  "agent_revision": "<mjolnir git sha>",
  "cmdline": "console=ttyS0 reboot=k panic=1 quiet root=/dev/pmem0 rw rootfstype=ext4 rootflags=dax init=/init initcall_blacklist=a,b,c",
  "built_at": "2026-12-08T12:00:00Z"
}
```

`cmdline` excludes `ip=`, `BUN_APP=` and the environment selector; the host appends
them. Tree contents: `/init`, `/bin/bun`, glibc loader and libraries Bun needs,
`/bin/mjolnir-boot-agent`, `/etc/passwd`, `/etc/group`, `/etc/hosts`
(`127.0.0.1 localhost` and `::1 localhost`), and empty `/app`, `/proc`, `/sys`,
`/dev`, `/tmp`.

## Kernel command line appended by the host

`<cmdline> ip=<guest_ip>::<gateway>:<netmask>::eth0:off[:<dns0>[:<dns1>]] MJ_ENV=vsock BUN_APP=/app/<entry>`

`MJ_ENV=vsock` is the only selector. `/init`'s bootstrap child, when it is set,
connects to CID 2 port 5100, reads one environment frame v1 (spec
`bun-microkernel-guest`), validates the whole frame, and execs Bun with exactly
`PATH=/bin`, `HOME=/root`, `BUN_APP`, and the frame's pairs. Any failure exits the
child with status 78 before exec; `/init` prints `bun-microkernel: exit 78` and
powers off. Without `MJ_ENV`, `/init` behaves as before (no frame).

## Elixir catalog and image primitives (lane B)

`Mjolnir.BunMicrokernel.Catalog`

- `kind(base, root \\ nil)` → `{:ok, :linux | :bun_microkernel}` |
  `{:error, {:base_not_in_catalog, base}}`. No guest.json → `:linux`, but only if
  `@base/<base>` exists.
- `resolve(base, runtime, root \\ nil)` → `{:ok, pin}` where `pin` is
  `%{alias: String.t() | nil, pin: String.t(), bun_version: String.t(), cmdline:
  String.t(), tree: abs_path, guest: map}` | `{:error, term}` with terms
  `{:base_not_in_catalog, base}`, `{:runtime_not_exact, runtime}`,
  `{:bun_version_unavailable, want, have :: [String.t()]}`,
  `{:runtime_pin_mismatch, want, pin_version}`. `runtime` is nil or `"bun@X.Y.Z"`.
- `pins(root \\ nil)` → list of pin maps, newest first.
- `parse_command(cmd)` → `{:ok, entry}` | `{:error, {:command_not_bun, cmd}}`;
  accepts exactly `bun <file>` and `bun run <file>`.
- `validate_rel(path)` → `:ok` | `{:error, {:path_not_relative, path}}` (rejects
  absolute, `..`, empty, NUL).

`Mjolnir.BunMicrokernel.Image`

- `select(src_root, entry, globs)` → `{:ok, [rel_path]}` (entry first, sorted,
  deduped) | `{:error, {:entry_missing, entry} | {:symlink_escape, rel} | ...}`.
- `pack(pin, src_root, entry, globs, opts \\ [])` → `{:ok, %{path:, digest:,
  size:, entry:, files: [rel], reused: boolean}}`. Digest = SHA-256 over the pin
  name, the pin's guest.json bytes, and each selected file's rel path and bytes.
  Output `<image_dir>/<digest>.ext4`, mode 0444, reused when present.
  `image_dir` from `:bun_microkernel_image_dir`
  (default `/var/lib/mjolnir/images/bun-microkernel`).
- `cmdline(pin, net_config, entry, dns)` → the full kernel command line string.

## VM spawn options (lane D)

`Mjolnir.VM.spawn/1` with `kind: :bun_microkernel` and:
`image_path`, `guest_pin`, `boot_cmdline` (the pin's `cmdline`), `entry`, `port`,
`memory_mb` (default 128, floor 64), `env_source` which is
`{:deploy, owner_id, app_slug, target_env_map}` or `{:static, owner_id, map}`.
Persisted `spawn_config` keys: `"kind" => "bun-microkernel"`, `"image_path"`,
`"guest_pin"`, `"boot_cmdline"`, `"entry"`, `"port"`, `"env_ref"` (escrow record id
only, never values), `"env_source"` (shape without values: `"deploy"` with owner and
app, or `"static"` with owner and an escrow source id).
Errors before a process starts: `{:memory_below_floor, mb}`.
Linux-only operations on this kind return `{:error, :unsupported_guest_kind}`.
