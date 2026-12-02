/**
 * D4 protected `bridge.tracks` manifest, invite v=1 / context `mjolnir-call/v1/...`.
 * Transport-free: strict parsing, bounds, one-frame-per-group ordering and window derivation.
 *
 * Wire shape (exact): `{"<semantic>": {"timescale": <positive safe int|null>,
 * "maxAgeMs": <nonnegative safe int|null>, "priority": <int -128..127>}}`.
 *
 * The parser is a closed grammar, not `JSON.parse`, so duplicate keys are detected rather than
 * silently overwritten. Numbers must be canonical JSON integers (no fraction, exponent or `-0`);
 * any other value, a missing or extra field, or a bound violation rejects the WHOLE snapshot.
 */
export const MANIFEST = "bridge.tracks";
export const MANIFEST_LIMITS = Object.freeze({ bytes: 16 * 1024, entries: 32, nameBytes: 15 });
/** Supported invite/context versions. Anything else is refused before any subscription. */
export const INVITE_VERSION = 1;
export const CONTEXT_PREFIX = "mjolnir-call/v1/";
/** Media reorder allowance selected by I8; provisional pending C2 impairment validation. */
export const MEDIA_WINDOW_MS = 120n;
/** Catalog tracks keep zero reorder, like the manifest. */
export const CATALOG_NAMES: ReadonlySet<string> = new Set(["catalog.json"]);

export type TrackMeta = Readonly<{ timescale: number | null; maxAgeMs: number | null; priority: number }>;
export type Snapshot = ReadonlyMap<string, TrackMeta>;
export type ManifestError =
  | "too_large"
  | "utf8"
  | "syntax"
  | "not_object"
  | "too_many_entries"
  | "duplicate_key"
  | "bad_name"
  | "reserved_name"
  | "not_entry_object"
  | "extra_field"
  | "missing_field"
  | "bad_value";
export type ParseResult = { ok: true; snapshot: Snapshot } | { ok: false; error: ManifestError };

const utf8 = new TextEncoder();
const strictUtf8 = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });
const FIELDS = ["timescale", "maxAgeMs", "priority"] as const;
type Field = (typeof FIELDS)[number];

class Reject extends Error {
  readonly code: ManifestError;
  constructor(code: ManifestError) {
    super(code);
    this.code = code;
  }
}

/** True when `context` (the credential context bytes as text) is a supported v1 call context. */
export function supportedContext(context: string, inviteVersion: number): boolean {
  return inviteVersion === INVITE_VERSION && typeof context === "string" && context.startsWith(CONTEXT_PREFIX);
}

/** Validate one semantic name: nonempty well-formed string, at most 15 UTF-8 bytes, not reserved. */
export function nameError(name: unknown): ManifestError | undefined {
  if (typeof name !== "string" || name.length === 0 || !name.isWellFormed()) return "bad_name";
  if (utf8.encode(name).byteLength > MANIFEST_LIMITS.nameBytes) return "bad_name";
  if (name === MANIFEST) return "reserved_name";
  return undefined;
}

/** Parse and validate one decrypted manifest frame. Never partially applies anything. */
export function parseManifest(bytes: Uint8Array): ParseResult {
  if (!(bytes instanceof Uint8Array)) return { ok: false, error: "syntax" };
  if (bytes.byteLength > MANIFEST_LIMITS.bytes) return { ok: false, error: "too_large" };
  let text: string;
  try {
    text = strictUtf8.decode(bytes);
  } catch {
    return { ok: false, error: "utf8" };
  }
  try {
    return { ok: true, snapshot: new Parser(text).manifest() };
  } catch (e) {
    if (e instanceof Reject) return { ok: false, error: e.code };
    throw e;
  }
}

/**
 * Encode a snapshot in the exact wire shape (publisher side). Validates like the reader. Built
 * from the Map's own entries, never through a plain object, so every valid name (including
 * `__proto__` or `constructor`) is written exactly once and round-trips through `parseManifest`.
 */
export function encodeManifest(snapshot: Snapshot): Uint8Array {
  if (!(snapshot instanceof Map)) throw new TypeError("snapshot must be a Map");
  if (snapshot.size > MANIFEST_LIMITS.entries) throw new RangeError("manifest has too many entries");
  const parts: string[] = [];
  for (const [name, m] of snapshot) {
    const err = nameError(name) ?? metaError(m);
    if (err) throw new RangeError(`manifest entry ${JSON.stringify(name)}: ${err}`);
    parts.push(
      `${JSON.stringify(name)}:{"timescale":${m.timescale === null ? "null" : String(m.timescale)},` +
        `"maxAgeMs":${m.maxAgeMs === null ? "null" : String(m.maxAgeMs)},"priority":${String(m.priority)}}`,
    );
  }
  const bytes = utf8.encode(`{${parts.join(",")}}`);
  if (bytes.byteLength > MANIFEST_LIMITS.bytes) throw new RangeError("manifest exceeds 16 KiB");
  const back = parseManifest(bytes);
  if (!back.ok || back.snapshot.size !== snapshot.size) throw new Error("manifest encoding did not round-trip");
  return bytes;
}

export function metaError(m: TrackMeta): ManifestError | undefined {
  const ok =
    (m.timescale === null || (Number.isSafeInteger(m.timescale) && m.timescale > 0)) &&
    (m.maxAgeMs === null || (Number.isSafeInteger(m.maxAgeMs) && m.maxAgeMs >= 0)) &&
    Number.isInteger(m.priority) &&
    m.priority >= -128 &&
    m.priority <= 127 &&
    !Object.is(m.timescale, -0) &&
    !Object.is(m.maxAgeMs, -0) &&
    !Object.is(m.priority, -0);
  return ok ? undefined : "bad_value";
}

class Parser {
  #i = 0;
  readonly s: string;
  constructor(s: string) {
    this.s = s;
  }
  manifest(): Snapshot {
    this.#ws();
    const out = new Map<string, TrackMeta>();
    this.#object((name) => {
      if (out.has(name)) throw new Reject("duplicate_key");
      const err = nameError(name);
      if (err) throw new Reject(err);
      if (out.size >= MANIFEST_LIMITS.entries) throw new Reject("too_many_entries");
      out.set(name, this.#entry());
    }, "not_object");
    this.#ws();
    if (this.#i !== this.s.length) throw new Reject("syntax");
    return out;
  }
  #entry(): TrackMeta {
    const seen = new Map<Field, number | null>();
    this.#object((field) => {
      if (!(FIELDS as readonly string[]).includes(field)) throw new Reject("extra_field");
      if (seen.has(field as Field)) throw new Reject("duplicate_key");
      seen.set(field as Field, this.#scalar());
    }, "not_entry_object");
    for (const f of FIELDS) if (!seen.has(f)) throw new Reject("missing_field");
    const m: TrackMeta = Object.freeze({
      timescale: seen.get("timescale")!,
      maxAgeMs: seen.get("maxAgeMs")!,
      priority: seen.get("priority")!,
    });
    if (m.priority === null || metaError(m)) throw new Reject("bad_value");
    return m;
  }
  #object(member: (key: string) => void, notObject: ManifestError): void {
    if (this.s[this.#i] !== "{") throw new Reject(this.#valueStart() ? notObject : "syntax");
    this.#i++;
    this.#ws();
    if (this.s[this.#i] === "}") {
      this.#i++;
      return;
    }
    for (;;) {
      if (this.s[this.#i] !== '"') throw new Reject("syntax");
      const key = this.#string();
      this.#ws();
      if (this.s[this.#i++] !== ":") throw new Reject("syntax");
      this.#ws();
      member(key);
      this.#ws();
      const c = this.s[this.#i++];
      if (c === "}") return;
      if (c !== ",") throw new Reject("syntax");
      this.#ws();
    }
  }
  #valueStart(): boolean {
    const c = this.s[this.#i];
    return c !== undefined && /["\[0-9\-tfn]/.test(c);
  }
  #scalar(): number | null {
    if (this.s.startsWith("null", this.#i)) {
      this.#i += 4;
      return null;
    }
    const m = /^-?(?:0|[1-9][0-9]*)/.exec(this.s.slice(this.#i, this.#i + 24));
    if (!m) throw new Reject(this.#valueStart() ? "bad_value" : "syntax");
    const after = this.s[this.#i + m[0].length];
    if (after === "." || after === "e" || after === "E") throw new Reject("bad_value");
    if (m[0] === "-0") throw new Reject("bad_value");
    const n = Number(m[0]);
    if (!Number.isSafeInteger(n)) throw new Reject("bad_value");
    this.#i += m[0].length;
    return n;
  }
  #string(): string {
    this.#i++;
    let out = "";
    for (;;) {
      const c = this.s[this.#i++];
      if (c === undefined) throw new Reject("syntax");
      if (c === '"') return out;
      if (c < " ") throw new Reject("syntax");
      if (c !== "\\") {
        out += c;
        continue;
      }
      const e = this.s[this.#i++];
      const simple: Record<string, string> = { '"': '"', "\\": "\\", "/": "/", b: "\b", f: "\f", n: "\n", r: "\r", t: "\t" };
      if (e !== undefined && e in simple) out += simple[e];
      else if (e === "u") {
        const hex = this.s.slice(this.#i, this.#i + 4);
        if (!/^[0-9a-fA-F]{4}$/.test(hex)) throw new Reject("syntax");
        out += String.fromCharCode(parseInt(hex, 16));
        this.#i += 4;
      } else throw new Reject("syntax");
    }
  }
  #ws(): void {
    while (this.#i < this.s.length && " \t\n\r".includes(this.s[this.#i])) this.#i++;
  }
}

/**
 * Reorder window, in authenticated group-start units, for a semantic track (spec group-order
 * requirement). Manifest and catalog: 0. Media with null timescale: 0, never inferred from relay
 * TRACK_INFO or timestamps. Media with a positive timescale: floor(120 ms * timescale / 1000),
 * computed in bigint so no intermediate loses precision.
 */
export function windowFor(name: string, meta: TrackMeta | undefined): bigint {
  if (name === MANIFEST || CATALOG_NAMES.has(name)) return 0n;
  if (!meta || meta.timescale === null) return 0n;
  return (MEDIA_WINDOW_MS * BigInt(meta.timescale)) / 1000n;
}

/** Relay TRACK_INFO as observed; only compared, never substituted. */
export type ObservedInfo = Readonly<{ timescale?: number | null; maxAgeMs?: number | null; priority?: number }>;
export type MetadataDifference = Readonly<{
  kind: "metadata_difference";
  track: string;
  fields: readonly ("timescale" | "maxAgeMs" | "priority" | "window")[];
}>;

/**
 * Report (never reject, never substitute) where relay TRACK_INFO or the tracker's fixed window
 * differs from the authenticated manifest. Manifest null vs relay 1000 (moq-lite-06's encoding
 * of a scale-less track) is reported like any other difference.
 */
export function metadataDifference(
  track: string,
  meta: TrackMeta,
  observed: ObservedInfo | undefined,
  trackerWindow?: bigint,
): MetadataDifference | undefined {
  const fields: ("timescale" | "maxAgeMs" | "priority" | "window")[] = [];
  if (observed) {
    if ("timescale" in observed && observed.timescale !== meta.timescale) fields.push("timescale");
    if ("maxAgeMs" in observed && observed.maxAgeMs !== meta.maxAgeMs) fields.push("maxAgeMs");
    if ("priority" in observed && observed.priority !== meta.priority) fields.push("priority");
  }
  if (trackerWindow !== undefined && trackerWindow !== windowFor(track, meta)) fields.push("window");
  return fields.length ? Object.freeze({ kind: "metadata_difference", track, fields: Object.freeze(fields) }) : undefined;
}

export type GateResult =
  | { kind: "applied"; group: bigint; snapshot: Snapshot }
  | { kind: "refused"; group: bigint; reason: "index_nonzero" | "not_newer" | ManifestError };

/**
 * Manifest application order for ONE kid/label/epoch (N1). Feed only frames the C1 handle
 * delivered (authenticated, zero window). A frame with index other than 0 never applies,
 * including index 1 arriving first after resume. The first consumed index-0 frame decides its
 * group: invalid JSON is not rescued by a later frame and a re-offer cannot reset the decision.
 * Applies a valid snapshot at once (no waiting for group end) only when its group is strictly
 * greater than every group already decided.
 */
export class ManifestGate {
  #decided = -1n;
  #applied: { group: bigint; snapshot: Snapshot } | undefined;
  get applied(): Readonly<{ group: bigint; snapshot: Snapshot }> | undefined {
    return this.#applied;
  }
  offer(group: bigint, index: number, plaintext: Uint8Array): GateResult {
    if (typeof group !== "bigint" || group < 0n) throw new RangeError("invalid group");
    if (index !== 0) return { kind: "refused", group, reason: "index_nonzero" };
    if (group <= this.#decided) return { kind: "refused", group, reason: "not_newer" };
    this.#decided = group;
    const parsed = parseManifest(plaintext);
    if (!parsed.ok) return { kind: "refused", group, reason: parsed.error };
    this.#applied = { group, snapshot: parsed.snapshot };
    return { kind: "applied", group, snapshot: parsed.snapshot };
  }
}
