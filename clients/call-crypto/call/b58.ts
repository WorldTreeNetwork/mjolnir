// SPDX-License-Identifier: AGPL-3.0-or-later
// Canonical base58 (Bitcoin alphabet) decode for owner ids.
// Adapted from native/mjolnir_room/src/room.js `b58decode` (MIT, World Tree Network Foundation),
// copied into this AGPL page per the option (b) boundary: MIT -> AGPL with attribution, never the reverse.
const ALPHABET = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";

export function b58decode(text: string): Uint8Array | null {
  if (typeof text !== "string" || text.length === 0 || text.length > 64) return null;
  let n = 0n;
  for (const ch of text) {
    const v = ALPHABET.indexOf(ch);
    if (v < 0) return null;
    n = n * 58n + BigInt(v);
  }
  const body: number[] = [];
  while (n > 0n) {
    body.unshift(Number(n & 0xffn));
    n >>= 8n;
  }
  let zeros = 0;
  while (zeros < text.length && text[zeros] === "1") zeros++;
  const out = new Uint8Array(zeros + body.length);
  out.set(body, zeros);
  if (b58encode(out) !== text) return null; // canonical spelling only
  return out;
}

export function b58encode(bytes: Uint8Array): string {
  let n = 0n;
  for (const b of bytes) n = (n << 8n) | BigInt(b);
  let s = "";
  while (n > 0n) {
    s = ALPHABET[Number(n % 58n)] + s;
    n /= 58n;
  }
  for (const b of bytes) {
    if (b !== 0) break;
    s = "1" + s;
  }
  return s;
}
