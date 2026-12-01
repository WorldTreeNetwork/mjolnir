#!/usr/bin/env python3
"""Resolve consumer-graph identities against the exact scratch roots."""

import json
import sys
from pathlib import Path


NAMES = [
    "hang", "kio", "kio-macros", "moq-auth", "moq-congestion", "moq-crypto",
    "moq-json", "moq-loc", "moq-msf", "moq-mux", "moq-net", "moq-pattern",
    "moq-quic", "moq-relay", "moq-sock", "moq-stats", "moq-tokio", "moq-uring",
    "qmux",
]
LIVE = {
    "iroh-live", "iroh-live-node", "moq-ext-access", "moq-ext-adaptive",
    "moq-ext-json", "moq-transport-iroh",
}


def under(path: Path, root: Path) -> bool:
    try:
        path.resolve().relative_to(root.resolve())
    except ValueError:
        return False
    return True


def place(manifest: Path, moq: Path, vendor: Path, consumer: Path):
    resolved = manifest.resolve()
    if under(resolved, moq):
        return "patched-tree", resolved.relative_to(moq.resolve()).as_posix()
    if under(resolved, vendor):
        return "vendor", "native/vendor/moq-webrtc/Cargo.toml"
    if under(resolved, consumer):
        return "consumer", "native/mjolnir_relay/Cargo.toml"
    text = resolved.as_posix()
    if "/moq-webrtc" in text or "/mjolnir_relay" in text or "/rs/" in text:
        raise SystemExit(f"foreign path: {text}")
    return "external", ""


def norm_id(ident: str, where: str, moq: Path, vendor: Path, consumer: Path) -> str:
    if "file://" not in ident:
        return ident
    suffix = ident.split("#", 1)[1] if "#" in ident else ""
    loc = Path(ident.split("file://", 1)[1].split("#", 1)[0]).resolve()
    if where == "patched-tree":
        rel = loc.relative_to(moq.resolve()).as_posix()
        label = "moq-tree/" + rel
    elif where == "vendor":
        loc.relative_to(vendor.resolve())
        label = "vendor/native/vendor/moq-webrtc"
    elif where == "consumer":
        loc.relative_to(consumer.resolve())
        label = "consumer/native/mjolnir_relay"
    else:
        raise SystemExit(f"absolute id outside declared trees: {ident}")
    body = "path+file://" + label
    return f"{body}#{suffix}" if suffix else body


def record(meta, moq: Path, shift: Path, moq_tree, relay_tree, vendor_tree, lock_sha):
    vendor = (shift / "native/vendor/moq-webrtc").resolve()
    consumer = (shift / "native/mjolnir_relay").resolve()
    moq = moq.resolve()
    by = {}
    for pkg in meta["packages"]:
        by.setdefault(pkg["name"], []).append(pkg)

    rows = []
    for name in NAMES:
        pkgs = by.get(name, [])
        if len(pkgs) != 1:
            raise SystemExit(f"{name}: {len(pkgs)} identities")
        pkg = pkgs[0]
        src = Path(pkg.get("manifest_path") or "")
        root = src.resolve().parent
        if not under(root, moq):
            raise SystemExit(f"{name} is not on the patched tree: {src}")
        rel = root.relative_to(moq).as_posix()
        ident = pkg.get("id", "")
        if "github.com/moq-dev/moq" in ident or "git+" in (pkg.get("source") or ""):
            raise SystemExit(f"{name} still has a git identity: {ident}")
        rows.append({
            "name": name,
            "version": pkg["version"],
            "source": "patched-tree",
            "manifest": f"{rel}/Cargo.toml",
        })

    webrtc = by.get("moq-webrtc", [])
    if len(webrtc) != 1:
        raise SystemExit(f"moq-webrtc identities: {len(webrtc)}")
    wsrc = Path(webrtc[0]["manifest_path"]).resolve()
    if not under(wsrc, vendor):
        raise SystemExit(f"moq-webrtc is not the vendor tree: {wsrc}")
    rows.append({
        "name": "moq-webrtc",
        "version": webrtc[0]["version"],
        "source": "vendor",
        "manifest": "native/vendor/moq-webrtc/Cargo.toml",
    })

    for name in sorted(LIVE):
        pkgs = by.get(name, [])
        if len(pkgs) != 1:
            raise SystemExit(f"{name}: {len(pkgs)} identities")
        src = pkgs[0].get("source") or ""
        if "747b1bd" not in src:
            raise SystemExit(f"{name} source is not iroh-live 747b1bd: {src}")
        rows.append({
            "name": name,
            "version": pkgs[0]["version"],
            "source": "git",
            "rev": "747b1bd0567d2f6b019a89633c04e6561ccac460",
        })

    iroh = by.get("iroh", [])
    if len(iroh) != 1:
        raise SystemExit(f"iroh identities: {len(iroh)}")
    if iroh[0]["version"] != "1.5.0":
        raise SystemExit(f"resolved iroh is {iroh[0]['version']}, want 1.5.0")
    src = iroh[0].get("source") or ""
    if not src.startswith("registry+"):
        raise SystemExit(f"iroh source is not the registry: {src}")
    rows.append({"name": "iroh", "version": "1.5.0", "source": "registry"})

    for pkg in meta["packages"]:
        blob = f"{pkg.get('source') or ''} {pkg.get('id') or ''}"
        if "github.com/moq-dev/moq" in blob:
            raise SystemExit(f"git moq identity survived: {pkg['name']} {blob}")

    resolved = []
    for pkg in sorted(meta["packages"], key=lambda item: item["name"]):
        manifest = Path(pkg.get("manifest_path") or "")
        where, rel = place(manifest, moq, vendor, consumer)
        ident = norm_id(pkg.get("id") or "", where, moq, vendor, consumer)
        resolved.append({
            "name": pkg["name"],
            "version": pkg["version"],
            "id": ident,
            "source": pkg.get("source") or "",
            "where": where,
            "manifest": rel,
        })
    return {
        "moq_tree": moq_tree,
        "relay_tree": relay_tree,
        "vendor_tree": vendor_tree,
        "lock_sha256": lock_sha,
        "packages": rows,
        "resolved": resolved,
        "note": "Paths are relative to the declared scratch roots. Foreign vendor and relay paths are refused.",
    }


def expect_foreign(fn):
    try:
        fn()
    except SystemExit as err:
        if err.code in (0, None):
            raise SystemExit("foreign path was accepted")
        return
    raise SystemExit("foreign path was accepted")


def self_check(moq: Path, shift: Path):
    moq.mkdir(parents=True, exist_ok=True)
    (shift / "native/vendor/moq-webrtc").mkdir(parents=True, exist_ok=True)
    (shift / "native/mjolnir_relay").mkdir(parents=True, exist_ok=True)
    vendor = shift / "native/vendor/moq-webrtc"
    consumer = shift / "native/mjolnir_relay"

    def base():
        return {
            "packages": [
                {"name": "iroh", "version": "1.5.0", "id": "registry+https://github.com/rust-lang/crates.io-index#iroh@1.5.0", "source": "registry+https://github.com/rust-lang/crates.io-index", "manifest_path": "/usr/local/cargo/registry/src/index.crates.io/iroh-1.5.0/Cargo.toml"},
            ]
        }

    for name in NAMES:
        root = moq / ("rs/kio/macros" if name == "kio-macros" else f"rs/{name}")
        base()  # silence
        meta_pkg = {
            "name": name,
            "version": "0.0.0",
            "id": f"path+file://{root}#0.0.0",
            "source": "",
            "manifest_path": str(root / "Cargo.toml"),
        }
        # filled below
        _ = meta_pkg

    packages = []
    for name in NAMES:
        root = moq / ("rs/kio/macros" if name == "kio-macros" else f"rs/{name}")
        packages.append({
            "name": name,
            "version": "0.0.0",
            "id": f"path+file://{root}#0.0.0",
            "source": "",
            "manifest_path": str(root / "Cargo.toml"),
        })
    packages.append({
        "name": "moq-webrtc",
        "version": "0.3.12",
        "id": f"path+file://{vendor}#0.3.12",
        "source": "",
        "manifest_path": str(vendor / "Cargo.toml"),
    })
    packages.append({
        "name": "mjolnir-relay",
        "version": "0.1.0",
        "id": f"path+file://{consumer}#mjolnir-relay@0.1.0",
        "source": "",
        "manifest_path": str(consumer / "Cargo.toml"),
    })
    for name in LIVE:
        packages.append({
            "name": name,
            "version": "0.1.0",
            "id": f"git+https://github.com/n0-computer/iroh-live?rev=747b1bd#{name}@0.1.0",
            "source": "git+https://github.com/n0-computer/iroh-live?rev=747b1bd0567d2f6b019a89633c04e6561ccac460",
            "manifest_path": f"/usr/local/cargo/git/checkouts/iroh-live/{name}/Cargo.toml",
        })
    packages.append({
        "name": "iroh",
        "version": "1.5.0",
        "id": "registry+https://github.com/rust-lang/crates.io-index#iroh@1.5.0",
        "source": "registry+https://github.com/rust-lang/crates.io-index",
        "manifest_path": "/usr/local/cargo/registry/src/index.crates.io/iroh-1.5.0/Cargo.toml",
    })
    got = record({"packages": packages}, moq, shift, "moq", "relay", "vendor", "lock")
    hang = next(row for row in got["resolved"] if row["name"] == "hang")
    if hang["id"] != "path+file://moq-tree/rs/hang#0.0.0":
        raise SystemExit(f"moq id was not root-relative: {hang['id']}")
    if "/rs/" in str(moq) and hang["manifest"] != "rs/hang/Cargo.toml":
        raise SystemExit("normalization used a /rs/ substring inside the root")

    def foreign(manifest, ident):
        trial = json.loads(json.dumps(packages))
        for pkg in trial:
            if pkg["name"] == "moq-webrtc":
                pkg["manifest_path"] = manifest
                pkg["id"] = ident
        expect_foreign(lambda: record({"packages": trial}, moq, shift, "moq", "relay", "vendor", "lock"))

    foreign("/foreign/vendor/moq-webrtc/Cargo.toml", "path+file:///foreign/vendor/moq-webrtc#0.3.12")
    foreign("/foreign/mjolnir_relay/Cargo.toml", "path+file:///foreign/mjolnir_relay#mjolnir-relay@0.1.0")
    print("GRAPH_PATH_CHECKS=0")


def main():
    if len(sys.argv) >= 2 and sys.argv[1] == "--self-check":
        moq = Path(sys.argv[2]).resolve()
        shift = Path(sys.argv[3]).resolve()
        self_check(moq, shift)
        return
    meta = json.loads(Path(sys.argv[1]).read_text())
    out = Path(sys.argv[2])
    moq = Path(sys.argv[3])
    shift = Path(sys.argv[4])
    moq_tree, relay_tree, vendor_tree, lock_sha = sys.argv[5:9]
    built = record(meta, moq, shift, moq_tree, relay_tree, vendor_tree, lock_sha)
    out.write_text(json.dumps(built, indent=2) + "\n")
    print(f"GRAPH names={len(NAMES)} iroh=1.5.0 webrtc=vendor live=747b1bd")


if __name__ == "__main__":
    main()
