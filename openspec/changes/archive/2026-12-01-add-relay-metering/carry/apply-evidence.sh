#!/bin/sh
# Apply the 31 evidence overlays onto a copy of public moq 4a6f52248.
# Evidence check only. Not runtime.patch, not the artifact gate, and not a
# production pin change. Caller must pass a pristine base at that exact commit.
# Does not edit the Mjolnir pin, vendor tree, or this script's source repo.
# Usage: apply-evidence.sh <dest-dir> [patch-dir]
set -eu
dest=${1:?dest dir}
patch_dir=${2:-$(CDPATH= cd -- "$(dirname "$0")/../spikes" && pwd)}
base=4a6f522483168ace392718d68b58a402533c897d
if [ ! -d "$dest/.git" ] && [ ! -f "$dest/rs/moq-net/Cargo.toml" ]; then
  echo "dest must be a checkout of $base" >&2
  exit 2
fi
cd "$dest"
got=$(git rev-parse HEAD 2>/dev/null || true)
if [ -n "$got" ] && [ "$got" != "$base" ]; then
  echo "HEAD $got is not $base" >&2
  exit 2
fi

apply() {
  strip=$1
  name=$2
  want=$3
  file=$patch_dir/moq-4a6f52248-$name.patch
  got=$(sha256sum "$file" | awk '{print $1}')
  if [ "$got" != "$want" ]; then
    echo "HASH $name $got" >&2
    exit 3
  fi
  patch --batch --fuzz=0 -p"$strip" < "$file"
  echo "OK $name"
}

apply 1 hook 2ab51db523f33dcbdc801c804ef3a272c79dc6f52eef2c9b8ef0d3fb2fe9e852
apply 0 wt-setup fe2153490aefe42f2b24e6ed6c16acbf531fd129a291a26c509c2a93bd151c1e
apply 0 fanout f8bcd9873461ecf7984b5985940a07af88b7f4fa8e12af0a58112d9629cc9873
apply 0 refusal f3032ea53b1cd0b1a316c859813f4ddd33b305c25e898c182bb6530d44806c81
apply 0 datagram-send c6cc42dae3e937dbe9ec48a693ff1c44d72c00993c245dffa265b27b12cc30c6
apply 0 chunk-remainder a385d6570cd3a74b5aac3a6e59e3561fa3ed45f85f9321d61ad37fc0b77c520d
apply 0 canon-scatter 892a88ce8d7f5e503a2d5205c7d1fb33c135eaebd46e419f3646834588463458
apply 0 admission-guard a344f99c582556adef04d70b823890ec4aefed428c2fbecfa92b298225d68fa2
apply 0 report-barrier d1f0c71a019f308b15c5088e7238bcec467e818075591b3318ec075df21ab798
apply 0 observer-terminal 19b47dce45a48052290817d86395a6fc17c2076dd78b318fb1c7c2eb97bcab31
apply 0 account-owner 68b65c9ea7502118b024ef88d5076c7faede6b100275e3a37136b0388c13b506
apply 0 lite06-profile 50d677cebb4e2b8886bfd371c43f14c8b987fb722a154d6aa1660525b455ecec
apply 0 quota-abort e56a78eac4a608d9f3939a25faca581ff6b078182ca2751c2507e3eaf3e61904
apply 0 pull-slot f03bbb409d9dcb9f349cd1edf82ac4889adaf4094f2026c891641175dd287aad
apply 0 pull-refusal 9efab9724abe3e8182ab10ec64bf231c59843988fd2373d0117a3cd31ad1c97d
apply 0 pull-gate 1819530c0ab7511ed11e4b0c9f0ed317a10026464f11d9b8b1dc8862ba289fb8
apply 1 pull-proof e069c4cc804557a13df624b7a5b39d15dfbccaa8c3dc0b830f2719e185698f6b
apply 1 resolving-hold 389c294220c1b9cba3fbe2dbbfe9790d5a6323cc5c1a55f8dc978e35674bb603
apply 1 datagram-guard dc6bdbac847773477724ef40204490ba4b50c418a00ae0bf735007e991ae6c7f
apply 1 datagram-demand c1e2367a905eba41be1f4e6bde32dc6edbbd90d5519700137850f94571778add
apply 1 datagram-route-note 0104ae4a8434f49cfb860bce941af3556c9ff6e019bf84e8da45a1705ab859a4
apply 1 datagram-route-scale b712443ea1d07ed74fce64cfab4e1672fec05b5407231d6f652b5b4e29f6e5d2
apply 1 datagram-route-adopt 97b19725849ed41735515428bdabf1f0702b8b32da037edb636c6a861bab0162
apply 1 datagram-route-pending e6586bbcb44350caa0713b0c75aa1423660bf48e5c218d628f8296d6e07dd643
apply 1 datagram-route-replace 2e6b2260e6955f3a02b1e18f8f7b44644d5cea2f96a01187746cd06b20145f5e
apply 1 model-chunk 5fc3079d723fafb77a3e34e5e696eb0ba9d5245e7e0930c862dbc4be8b25413e
apply 1 partial-fetch 9687184fc82b7a6b37ac73363150bc3e0721fead647a7044858d88c16caa3e06
apply 1 post-reserve-abort 8303b4d8b70dd16c32786146c58e357b9d4a6af09802f1bcc06ce849faac4b62
apply 1 datagram-compose 256fca66f52141b425818662c5b1064bef6a56ea1f0e0fc41105811aaf97750f
apply 1 datagram-iroh 2daf63cc7dfce859b978845802b5503d3ea590617faeec913980883e15f13d5e
apply 1 fixture-compat e2b448e92d40b2b9e6255316dcb40532571c2b445bcabb4e519a3d44bf0188e8
echo "EVIDENCE_APPLIED $base"
