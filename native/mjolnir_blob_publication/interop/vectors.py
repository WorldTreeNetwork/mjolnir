# /// script
# requires-python = ">=3.11"
# dependencies = ["blake3==1.0.8", "cryptography==46.0.3"]
# ///
"""Independent implementation of the record format, and source of the vectors.

SPDX-License-Identifier: MIT OR Apache-2.0

This file shares no code with the Rust crate: it has its own CBOR writer and
uses other BLAKE3 and Ed25519 implementations. It writes tests/vectors/v1.json.
The Rust tests build the same records from typed values and compare every byte.

    uv run interop/vectors.py           # check the committed file
    uv run interop/vectors.py --write   # regenerate it

Every seed here is a public test value. Never publish with one.
"""

import hashlib
import json
import pathlib
import sys

from blake3 import blake3
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

CONTEXT = "mjolnir-blob-publication/v1"
OUT = pathlib.Path(__file__).parent.parent / "tests" / "vectors" / "v1.json"
NOW = 1_800_000_000
DAY = 86_400
ED25519_L = 2**252 + 27742317777372353535851937790883648493


class Raw(bytes):
    """Bytes that are already CBOR."""


def head(major, n):
    if n < 24:
        return bytes([major << 5 | n])
    for info, width in ((24, 1), (25, 2), (26, 4), (27, 8)):
        if n < 1 << 8 * width:
            return bytes([major << 5 | info]) + n.to_bytes(width, "big")
    raise ValueError(n)


def pairs(items):
    """A map in the given order, right or wrong."""
    return Raw(head(5, len(items)) + b"".join(enc(k) + enc(v) for k, v in items))


def enc(value):
    if isinstance(value, Raw):
        return bytes(value)
    if isinstance(value, int):
        return head(0, value)
    if isinstance(value, bytes):
        return head(2, len(value)) + value
    if isinstance(value, str):
        return head(3, len(value.encode())) + value.encode()
    if isinstance(value, list):
        return head(4, len(value)) + b"".join(map(enc, value))
    if isinstance(value, dict):
        return bytes(pairs(sorted(value.items(), key=lambda kv: enc(kv[0]))))
    raise TypeError(type(value))


class Key:
    def __init__(self, byte):
        self.seed = bytes([byte]) * 32
        self.secret = Ed25519PrivateKey.from_private_bytes(self.seed)
        self.public = self.secret.public_key().public_bytes_raw()

    def fingerprint(self):
        return blake3(enc({"alg": "ed25519", "key": self.public})).digest()


OWNER, CI, OTHER = Key(1), Key(2), Key(3)
NS = OWNER.fingerprint()


def payload(kind, rec):
    return enc([CONTEXT, kind, rec])


def envelope(public, rec, sig, pub_alg="ed25519", sig_alg="ed25519"):
    return enc(
        {
            "pub": {"alg": pub_alg, "key": public},
            "rec": rec,
            "sig": {"alg": sig_alg, "sig": sig},
        }
    )


def seal(rec, key, kind):
    """Sign record bytes, valid or not."""
    rec = bytes(rec) if isinstance(rec, bytes) else enc(rec)
    return envelope(key.public, rec, key.secret.sign(payload(kind, rec)))


def record_id(record):
    return blake3(payload(record["kind"], enc(record))).digest()


def without(record, *fields):
    return {k: v for k, v in record.items() if k not in fields}


# --- records -----------------------------------------------------------------


def artifact(role, data, media, filename, **extra):
    return {
        "role": role,
        "root": blake3(data).digest(),
        "length": len(data),
        "sha256": hashlib.sha256(data).digest(),
        "media": media,
        "filename": filename,
        **extra,
    }


DELEGATE = {
    "key": CI.public,
    "names": ["edgebox-image", "edgebox-tools"],
    "ops": ["head", "release", "upload"],
    "nbf": NOW - DAY,
    "exp": NOW + 200 * DAY,
}
AUTHORITY = {
    "v": 1,
    "kind": "authority",
    "ns": NS,
    "seq": 1,
    "issued": NOW - DAY,
    "expires": NOW + 300 * DAY,
    "delegates": [DELEGATE],
}
AUTHORITY_2 = AUTHORITY | {
    "seq": 2,
    "prev": record_id(AUTHORITY),
    "issued": NOW,
    "delegates": [],
}
IMAGE = artifact("image", b"image bytes", "application/octet-stream", "edgebox.img.xz")
SUM = artifact("checksum", b"checksum\n", "text/plain", "edgebox.img.xz.sha256")
RELEASE = {
    "v": 1,
    "kind": "release",
    "ns": NS,
    "name": "edgebox-image",
    "version": "2027.01.15+pi5",
    "build": 41,
    "created": NOW - 600,
    "commit": bytes(range(20)),
    "visibility": "public",
    "retain_until": NOW + 30 * DAY,
    "artifacts": [IMAGE, SUM],
}
RESTRICTED = without(RELEASE, "commit") | {
    "name": "guild-notes",
    "build": 0,
    "visibility": "restricted",
    "artifacts": [
        artifact(
            "archive",
            b"",
            "application/vnd.example+cbor",
            "notes.bin",
            encryption={"scheme": "recrypt/v1", "params": b"\x01\x02"},
        )
    ],
}
HEAD = {
    "v": 1,
    "kind": "head",
    "ns": NS,
    "name": "edgebox-image",
    "seq": 1,
    "release": record_id(RELEASE),
    "issued": NOW - 300,
    "expires": NOW + 60 * DAY,
}
HEAD_2 = HEAD | {"seq": 2, "prev": record_id(HEAD), "issued": NOW}
WITHDRAWAL = {
    "v": 1,
    "kind": "withdrawal",
    "ns": NS,
    "name": "edgebox-image",
    "release": record_id(RELEASE),
    "issued": NOW,
    "reason": "Image does not boot.",
}
UPLOAD = {
    "v": 1,
    "kind": "upload",
    "ns": NS,
    "name": "edgebox-image",
    "aud": "https://ingest.example/v1",
    "nonce": bytes([0xA5]) * 32,
    "root": IMAGE["root"],
    "length": IMAGE["length"],
    "expires": NOW + 300,
}

VALID = [
    ("authority", AUTHORITY, OWNER),
    ("authority-2-removes-delegate", AUTHORITY_2, OWNER),
    ("release", RELEASE, CI),
    ("release-restricted", RESTRICTED, OWNER),
    ("head", HEAD, CI),
    ("head-2", HEAD_2, OWNER),
    ("withdrawal", WITHDRAWAL, OWNER),
    ("upload", UPLOAD, CI),
]


# --- rejections --------------------------------------------------------------


def changed(record, **fields):
    return seal(record | fields, OWNER, record["kind"])


def release_with(**fields):
    return changed(RELEASE, artifacts=[IMAGE | fields])


def delegate_with(**fields):
    return changed(AUTHORITY, delegates=[DELEGATE | fields])


def head_map(**raw):
    """HEAD in canonical order, with some values replaced by raw CBOR."""
    items = sorted(HEAD.items(), key=lambda kv: enc(kv[0]))
    return [(k, raw.get(k, v)) for k, v in items]


def login_signature():
    challenge = enc({"v": 1, "aud": "a", "nonce": bytes(16), "iat": 0, "exp": 9})
    signed = enc(["identikey-auth/v1", "challenge", challenge])
    return envelope(OWNER.public, enc(HEAD), OWNER.secret.sign(signed))


def malleated():
    sig = OWNER.secret.sign(payload("head", enc(HEAD)))
    s = int.from_bytes(sig[32:], "little") + ED25519_L
    return envelope(OWNER.public, enc(HEAD), sig[:32] + s.to_bytes(32, "little"))


def rejections():
    good = seal(HEAD, OWNER, "head")
    items = head_map()
    swapped = [items[1], items[0], *items[2:]]
    identity = b"\x01" + bytes(31)
    sig = OWNER.secret.sign(payload("head", enc(HEAD)))
    many = [IMAGE | {"role": f"r{i}", "filename": f"f{i}"} for i in range(17)]
    sites_ns = blake3(OWNER.public).digest()

    def raw(items):
        return seal(pairs(items), OWNER, "head")

    # (name, open as, envelope, EnvelopeError variant)
    yield "envelope-trailing-byte", "head", good + b"\0", "TrailingBytes"
    yield "envelope-truncated", "head", good[:-1], "Truncated"
    yield "envelope-empty", "head", b"", "Truncated"
    yield "envelope-unknown-field", "head", enc(
        {
            "pub": {"alg": "ed25519", "key": OWNER.public},
            "rec": enc(HEAD),
            "sig": {"alg": "ed25519", "sig": sig},
            "x": 1,
        }
    ), "UnknownField"
    yield "envelope-nested", "head", b"\x81" * 64, "TooDeep"
    yield "record-nested", "head", seal(b"\x81" * 64, OWNER, "head"), "TooDeep"
    yield "record-huge-array", "head", seal(
        b"\x9b" + b"\xff" * 8, OWNER, "head"
    ), "Truncated"
    yield "record-huge-map", "head", seal(
        b"\xbb" + b"\xff" * 8, OWNER, "head"
    ), "Truncated"
    yield "record-huge-bytes", "head", seal(
        b"\x5b" + b"\xff" * 8, OWNER, "head"
    ), "Truncated"
    yield "record-not-a-map", "head", seal([], OWNER, "head"), "WrongType"
    yield "record-trailing-byte", "head", seal(
        enc(HEAD) + b"\0", OWNER, "head"
    ), "TrailingBytes"
    yield "non-minimal-integer", "head", raw(
        head_map(seq=Raw(b"\x18\x01"))
    ), "NonMinimalInteger"
    yield "non-minimal-length", "head", raw(
        head_map(name=Raw(b"\x78\x0dedgebox-image"))
    ), "NonMinimalInteger"
    yield "misordered-keys", "head", raw(swapped), "MisorderedKey"
    yield "duplicate-key", "head", raw([items[0], *items]), "DuplicateKey"
    yield "null-field", "head", raw(head_map(seq=Raw(b"\xf6"))), "UnsupportedItem"
    yield "float-integer", "head", raw(
        head_map(seq=Raw(b"\xf9\x3c\x00"))
    ), "UnsupportedItem"
    yield "negative-integer", "head", raw(
        head_map(seq=Raw(b"\x20"))
    ), "UnsupportedItem"
    yield "tagged-integer", "head", raw(
        head_map(issued=Raw(b"\xc1" + enc(NOW)))
    ), "UnsupportedItem"
    yield "indefinite-text", "head", raw(
        head_map(name=Raw(b"\x7f\x61a\xff"))
    ), "UnsupportedItem"
    yield "integer-key", "head", raw([(0, 0), *items]), "UnknownField"
    yield "non-nfc-text", "head", changed(HEAD, name="é"), "InvalidText"
    yield "invalid-utf8", "head", raw(
        head_map(name=Raw(b"\x61\xff"))
    ), "InvalidText"
    yield "unknown-field", "head", changed(HEAD, note="x"), "UnknownField"
    yield "missing-field", "head", seal(
        without(HEAD, "expires"), OWNER, "head"
    ), "MissingField"
    yield "wrong-type", "head", changed(HEAD, release="x"), "WrongType"
    yield "short-hash", "head", changed(HEAD, release=bytes(31)), "WrongType"
    yield "unknown-version", "head", changed(HEAD, v=2), "UnsupportedVersion"
    yield "unknown-kind", "head", seal(
        HEAD | {"kind": "mirror"}, OWNER, "mirror"
    ), "UnknownKind"

    yield "wrong-kind", "head", seal(RELEASE, OWNER, "release"), "KindMismatch"
    yield "signed-as-another-kind", "head", seal(
        HEAD, OWNER, "release"
    ), "BadSignature"
    yield "login-challenge-signature", "head", login_signature(), "BadSignature"
    yield "bare-record-signature", "head", envelope(
        OWNER.public, enc(HEAD), OWNER.secret.sign(enc(HEAD))
    ), "BadSignature"
    yield "another-key", "head", envelope(CI.public, enc(HEAD), sig), "BadSignature"
    yield "malleated-signature", "head", malleated(), "BadSignature"
    yield "small-order-key", "head", envelope(
        identity, enc(HEAD), identity + bytes(32)
    ), "BadSignature"
    yield "short-signature", "head", envelope(
        OWNER.public, enc(HEAD), sig[:63]
    ), "BadSignature"
    yield "p256-key", "head", envelope(
        OWNER.public, enc(HEAD), sig, pub_alg="p256"
    ), "UnsupportedAlgorithm"
    yield "p256-signature", "head", envelope(
        OWNER.public, enc(HEAD), sig, sig_alg="p256"
    ), "UnsupportedAlgorithm"

    yield "authority-by-delegate", "authority", seal(
        AUTHORITY, CI, "authority"
    ), "NotOwner"
    yield "authority-sites-fingerprint", "authority", changed(
        AUTHORITY, ns=sites_ns
    ), "NotOwner"

    values = {
        "sequence-zero": changed(HEAD, seq=0),
        "first-with-predecessor": changed(HEAD, prev=bytes(32)),
        "second-without-predecessor": changed(HEAD, seq=2),
        "expires-at-issue": changed(HEAD, expires=HEAD["issued"]),
        "uppercase-name": changed(HEAD, name="Edgebox"),
        "wildcard-name": changed(HEAD, name="*"),
        "long-name": changed(HEAD, name="a" * 65),
    }
    for name, data in values.items():
        yield name, "head", data, "Value"
    values = {
        "delegate-wildcard-name": delegate_with(names=["*"]),
        "delegate-no-names": delegate_with(names=[]),
        "delegate-unsorted-names": delegate_with(names=["b", "a"]),
        "delegate-repeated-name": delegate_with(names=["a", "a"]),
        "delegate-too-many-names": delegate_with(
            names=[f"n{i:02}" for i in range(17)]
        ),
        "delegate-no-operations": delegate_with(ops=[]),
        "delegate-unknown-operation": delegate_with(ops=["authority"]),
        "delegate-empty-window": delegate_with(exp=DELEGATE["nbf"]),
        "delegate-is-owner": delegate_with(key=OWNER.public),
        "delegate-listed-twice": changed(AUTHORITY, delegates=[DELEGATE] * 2),
        "too-many-delegates": changed(
            AUTHORITY,
            delegates=[DELEGATE | {"key": bytes([i]) * 32} for i in range(17)],
        ),
    }
    for name, data in values.items():
        yield name, "authority", data, "Value"
    values = {
        "filename-separator": release_with(filename="a/b"),
        "filename-backslash": release_with(filename="a\\b"),
        "filename-leading-dot": release_with(filename=".bashrc"),
        "filename-quote": release_with(filename='a"b'),
        "filename-line-break": release_with(filename="a\r\nb"),
        "filename-trailing-newline": release_with(filename="a\n"),
        "filename-empty": release_with(filename=""),
        "media-parameters": release_with(media="text/plain; charset=utf-8"),
        "media-uppercase": release_with(media="Text/plain"),
        "media-no-subtype": release_with(media="text/"),
        "no-artifacts": changed(RELEASE, artifacts=[]),
        "too-many-artifacts": changed(RELEASE, artifacts=many),
        "repeated-role": changed(RELEASE, artifacts=[IMAGE, SUM | {"role": "image"}]),
        "repeated-filename": changed(
            RELEASE, artifacts=[IMAGE, SUM | {"filename": IMAGE["filename"]}]
        ),
        "one-root-two-lengths": changed(
            RELEASE, artifacts=[IMAGE, SUM | {"root": IMAGE["root"]}]
        ),
        "unknown-visibility": changed(RELEASE, visibility="unlisted"),
        "restricted-without-encryption": changed(RELEASE, visibility="restricted"),
        "retained-before-created": changed(RELEASE, retain_until=0),
        "abbreviated-commit": changed(RELEASE, commit=bytes(4)),
        "oversize-encryption-params": release_with(
            encryption={"scheme": "x", "params": bytes(1025)}
        ),
    }
    for name, data in values.items():
        yield name, "release", data, "Value"
    yield "artifact-unknown-field", "release", release_with(url="x"), "UnknownField"
    yield "encryption-unknown-field", "release", release_with(
        encryption={"scheme": "x", "key": bytes(32)}
    ), "UnknownField"
    yield "delegate-unknown-field", "authority", delegate_with(admin=1), "UnknownField"
    yield "withdrawal-control-character", "withdrawal", changed(
        WITHDRAWAL, reason="a\x1b[2Jb"
    ), "Value"
    yield "upload-empty-audience", "upload", changed(UPLOAD, aud=""), "Value"
    yield "upload-short-nonce", "upload", changed(UPLOAD, nonce=bytes(16)), "WrongType"


def build():
    valid = []
    for name, record, key in VALID:
        rec = enc(record)
        signed = payload(record["kind"], rec)
        valid.append(
            {
                "name": name,
                "kind": record["kind"],
                "seed": key.seed.hex(),
                "record": rec.hex(),
                "payload": signed.hex(),
                "id": blake3(signed).hexdigest(),
                "signature": key.secret.sign(signed).hex(),
                "envelope": seal(rec, key, record["kind"]).hex(),
            }
        )
    return {
        "context": CONTEXT,
        "now": NOW,
        "keys": [
            {
                "seed": k.seed.hex(),
                "public": k.public.hex(),
                "namespace": k.fingerprint().hex(),
            }
            for k in (OWNER, CI, OTHER)
        ],
        "valid": valid,
        "rejected": [
            {"name": n, "open_as": k, "envelope": e.hex(), "error": err}
            for n, k, e, err in rejections()
        ],
    }


def main():
    text = json.dumps(build(), indent=1) + "\n"
    if sys.argv[1:] == ["--write"]:
        OUT.write_text(text)
    elif sys.argv[1:]:
        sys.exit(__doc__)
    elif OUT.read_text() != text:
        sys.exit(f"{OUT} differs from this implementation")
    print("ok")


main()
