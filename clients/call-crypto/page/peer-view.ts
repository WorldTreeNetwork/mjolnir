// SPDX-License-Identifier: AGPL-3.0-or-later
// What the page says about one remote person (mjolnir-rurh.5.3). Pure: no DOM, no timers.
//
// Two things the first production calls could not show (logs/prod-call/2026-12-26.md):
//   * whether the other person's video is arriving. A viewer saw a black box and "Playing." while
//     the sender's browser was sending no video at all;
//   * a subscription that fails to start or keeps being replaced (`track_failed`, `Refused:start`),
//     which the page neither showed nor logged.
//
// Both are derived from what the reader can observe, and each statement rests on one kind of
// evidence only (review 2026-12-27, findings 1, 5 and 7):
//   * "playing" means pictures were painted: the media time of the picture the renderer last
//     painted changed between two samples, and a picture is on the tile now. The decoder's frame
//     counter is not used: it counts encoded frames accepted for decoding, and grows over a blank
//     canvas. With no picture on the tile nothing is called playing, not even for a moment
//     (second review 2026-12-27: a decoder error cleared the tile to black under "Video playing.");
//   * a track's trouble is read from the DecryptBridge's own state for that track
//     (`DecryptBridge.tracks`), and ends only when the bridge delivered a frame of that same track
//     after the failure — and, for the rendition on the tile, pictures were painted after that.
//     Where that cannot be observed (a muted or idle track) the page says recovery is unconfirmed.
// Nothing here changes what is subscribed.
//
// Text that leaves this file for the console is built from fixed words and checked values only.
// A bridge report's `error` may be an Error message from the transport, so it is kept only when
// it is one of the typed codes listed below; any other text, however short, is logged as `other`.

// ---------- remote video ----------
export type PeerVideoCode =
  | "peer_video_off"
  | "peer_video_waiting"
  | "peer_video_still"
  | "peer_video_playing"
  | "peer_video_stalled"
  | "peer_video_paused"
  | "peer_video_error"
  | "peer_video_retrying"
  | "peer_video_gave_up";
/** No new picture for this long, after one was painted and while one is still on the tile, is "stalled". */
export const VIDEO_STALL_MS = 3_000;

/** One half-second sample of a person's tile, from their player. */
export interface VideoSample {
  /** The person's catalog lists an enabled video rendition; undefined before any catalog. */
  offered: boolean | undefined;
  /** Media time, in microseconds, of the picture the renderer painted last; undefined when none. */
  painted: number | undefined;
  /** The renderer reports the tile on screen in a shown tab. Otherwise nothing is downloaded. */
  visible: boolean;
  /** The renderer stopped drawing, or the decoder or its source holds a failure. */
  error: boolean;
  /** How many times the decoder has failed so far. A rise is a failure since the last sample. */
  failures?: number | undefined;
  /** The track name of the rendition the player selected, when known. A change is a replacement. */
  rendition?: string | undefined;
  /** What this page is doing about a failure the decoder holds (`VideoRetry.state`). */
  retry?: VideoRetryState | undefined;
}

// ---------- a person's video that failed in this browser (mjolnir-hqdn.2) ----------
/**
 * The pinned decoder keeps a failure for its source (watch/src/video/decoder.ts): the same stream,
 * track and settings are not tried by it again, whatever the sender does and however often the
 * connection is made anew. So the page builds that person's video path again itself: after each of
 * these waits, counted from the sample that first sees the failure, and then no more.
 */
export const VIDEO_RETRY_AFTER_MS: readonly number[] = [1_000, 5_000, 15_000];
/** This long with no failure held, and the tries are forgotten: a later failure has all of them again. */
export const VIDEO_RETRY_FORGIVEN_MS = 30_000;
/** `trying`: a failure is held and will be tried again. `given_up`: one is held and no try is left. */
export type VideoRetryState = "none" | "trying" | "given_up";

/**
 * Decides when one person's failed video path is built again. It is told, sample by sample,
 * whether the decoder holds a failure, and answers whether to build now. It builds nothing and
 * keeps no timer: a tab that takes no samples tries nothing.
 */
export class VideoRetry {
  #tries = 0;
  #held = false;
  /** When the failure now held is tried again; undefined with none held, and with no try left. */
  #dueAt: number | undefined;
  #clearSince: number | undefined;

  get state(): VideoRetryState {
    return !this.#held ? "none" : this.#dueAt === undefined ? "given_up" : "trying";
  }

  /** True: build the path again now. The path that held the failure is then gone, and with it the failure. */
  sample(now: number, held: boolean): boolean {
    if (!held) {
      this.#held = false;
      this.#dueAt = undefined;
      this.#clearSince ??= now;
      if (now - this.#clearSince >= VIDEO_RETRY_FORGIVEN_MS) this.#tries = 0;
      return false;
    }
    this.#clearSince = undefined;
    if (!this.#held) {
      this.#held = true;
      const wait = VIDEO_RETRY_AFTER_MS[this.#tries];
      this.#dueAt = wait === undefined ? undefined : now + wait;
    }
    if (this.#dueAt === undefined || now < this.#dueAt) return false;
    this.#tries += 1;
    this.#held = false;
    this.#dueAt = undefined;
    return true;
  }

  /**
   * The person asked (Reconnect): a new round. A failure held now is tried at the next sample, as
   * the first try of that round; with none held, the next failure has all the tries.
   */
  again(now: number): void {
    this.#tries = 0;
    if (this.#held) this.#dueAt = now;
  }
}

/**
 * Follows one person's video from the reader's half-second samples.
 *
 * A picture counts when the painted media time differs from the one in the previous sample, and
 * both samples were taken with the video offered, the tile visible, no error, no decoder failure
 * in between and the same rendition. Whenever one of those is not so, what was seen before is
 * dropped: the next sample is only the value to compare the following one with. So an old picture
 * left on the canvas, or a counter from before a camera was turned off, is never taken for a new one.
 *
 * What is said, with the video offered and the tile visible:
 *   error                              the renderer, the decoder or its source reports a failure
 *   retrying                           the same, and this page will build the video path again
 *   gave up                            the same, after the tries: Reconnect tries once more
 *   waiting                            no picture is on the tile
 *   still                              a picture is on the tile and no newer one has been seen
 *                                      since the last reset (a paused stream, or a tile just shown)
 *   playing                            a newer picture was painted within VIDEO_STALL_MS, and one is on the tile
 *   stalled                            as playing, but the last newer picture is older than that
 * The grace of VIDEO_STALL_MS is for a picture that is still there. A picture that is gone ends
 * "playing" in the sample that sees it gone.
 */
export class PeerVideo {
  #last: number | undefined;
  #based = false;
  #rendition: string | undefined;
  #failures: number | undefined;
  #paintedAt: number | undefined;
  #paints = 0;

  /** How many samples saw a newly painted picture, since this object was made. It never goes down. */
  get paints(): number {
    return this.#paints;
  }

  #drop(): void {
    this.#based = false;
    this.#last = undefined;
    this.#paintedAt = undefined;
  }

  /** Returns undefined while there is no catalog to judge by. */
  update(now: number, s: VideoSample): PeerVideoCode | undefined {
    // A decoder failure since the last sample: whatever was painted before it proves nothing now.
    const failedSince = s.failures !== undefined && this.#failures !== undefined && s.failures > this.#failures;
    this.#failures = s.failures;
    if (s.offered === undefined || !s.offered || s.error || !s.visible) {
      this.#drop();
      if (s.offered === undefined) return undefined;
      if (!s.offered) return "peer_video_off";
      // An offscreen tile or a hidden tab plays nothing here: that is not the person's video stopping.
      if (!s.error) return "peer_video_paused";
      return s.retry === "trying" ? "peer_video_retrying" : s.retry === "given_up" ? "peer_video_gave_up" : "peer_video_error";
    }
    if (this.#based && (s.rendition !== this.#rendition || failedSince)) this.#drop();
    this.#rendition = s.rendition;
    if (!this.#based) {
      this.#based = true;
      this.#last = s.painted;
      return s.painted === undefined ? "peer_video_waiting" : "peer_video_still";
    }
    if (s.painted === undefined) {
      // No picture on the tile: nothing is playing, whatever was painted a moment ago.
      this.#last = this.#paintedAt = undefined;
      return "peer_video_waiting";
    }
    if (s.painted !== this.#last) {
      this.#paintedAt = now;
      this.#paints += 1;
    }
    this.#last = s.painted;
    if (this.#paintedAt === undefined) return "peer_video_still";
    return now - this.#paintedAt <= VIDEO_STALL_MS ? "peer_video_playing" : "peer_video_stalled";
  }
}

// ---------- reports: what may be shown or logged ----------
/** The DecryptBridge report fields this file reads (bridge.ts `BridgeEvent`, read only). */
export interface ReaderReport {
  kind: string;
  track?: string;
  error?: string;
  action?: string;
  reason?: string;
  epoch?: string;
  names?: readonly string[];
}

export type TrackCode = "peer_track_reconnecting" | "peer_track_starting" | "peer_track_waiting" | "peer_track_unconfirmed" | "peer_track_failed";
export type TrackKind = "audio" | "video" | "screen" | "stream";
/** One checked report: every shown field is a fixed word or matches a narrow pattern. */
export interface TrackNote {
  event: "track_failed" | "track_refused" | "track_exhausted" | "track_reopened" | "track_refreshed" | "accepted" | "manifest_applied" | "probe_failed" | "probe_timeout" | "probe_refused" | "manifest_refused";
  /** The track name, or "" for a report about the whole stream. */
  track: string;
  kind: TrackKind;
  reason: string;
  action: string;
  /** `manifest_applied` only: the track names the person now lists, each checked like `track`. */
  names?: string[];
  /** `accepted` only: the stream's epoch, or "other" when it is not a plain word. Compared, never shown. */
  epoch?: string;
}

const NOTED = new Set<string>(["track_failed", "track_refused", "track_exhausted", "track_reopened", "track_refreshed", "accepted", "manifest_applied", "probe_failed", "probe_timeout", "probe_refused", "manifest_refused"]);
/** Reports that are not trouble: they only change what is shown, and have no console line. */
const QUIET = new Set<string>(["track_reopened", "accepted", "manifest_applied"]);

/**
 * Finding 7. A report's `error` is `Failure:<code>` or `Refused:<code>` for the two typed error
 * classes, and otherwise the message of whatever was thrown (bridge.ts `errName`), which this
 * page does not control. Only the typed codes below are logged. The lists are closed: the codes
 * of `Failure` (@moq/e2ee, pinned) and of `ReadRefused` (owned-reader.ts `RefusalCode`).
 */
export const FAILURE_CODES: readonly string[] = ["invalid_secret", "identity", "exhausted", "reuse", "oversize", "authentication"];
export const REFUSED_CODES: readonly string[] = ["busy", "closed", "cancelled", "association", "cap", "fail_closed", "start"];
/**
 * The words a report's `reason` can be: the refusal reasons and decision kinds of
 * reader-policy.ts, manifest.ts and bridge.ts. page/peer-view.test.ts checks the sources against it.
 */
export const REASONS: readonly string[] = [
  "retry_wait",
  "exhausted",
  "reopen_rate",
  "generation_limit",
  "track_limit",
  "name_limit",
  "too_many_entries",
  "index_nonzero",
  "not_newer",
  "datagrams_unsupported",
  "bad_name",
  "reserved_name",
  "unavailable_retryable",
  "stale",
  "ignored",
  "none",
];
/** What the reader does next (reader-policy.ts decision kinds). */
export const ACTIONS: readonly string[] = ["resubscribe", "unavailable_retryable", "stale", "ignored", "live", "none"];

/** A typed error code or a known reason word; any other text is `other`. */
export const safeReason = (s: unknown): string => {
  if (typeof s !== "string") return "other";
  const typed = /^(Failure|Refused):([a-z_]{1,40})$/.exec(s);
  if (typed) return (typed[1] === "Failure" ? FAILURE_CODES : REFUSED_CODES).includes(typed[2]!) ? s : "other";
  return REASONS.includes(s) ? s : "other";
};
const safeAction = (s: unknown): string => (typeof s === "string" && ACTIONS.includes(s) ? s : s === undefined ? "none" : "other");
/** Track names come from the other person's manifest: show only plain ones. */
export const safeTrack = (s: unknown): string => (typeof s === "string" && /^[A-Za-z0-9._/-]{1,64}$/.test(s) ? s : s === undefined ? "" : "unnamed");
export const trackKind = (name: string): TrackKind => (name.startsWith("audio") ? "audio" : name.startsWith("video") ? "video" : name.startsWith("screen") ? "screen" : "stream");

/** The part of a bridge report the page shows or logs, checked; undefined for every other report. */
export function note(e: ReaderReport): TrackNote | undefined {
  if (!NOTED.has(e.kind)) return undefined;
  const track = safeTrack(e.track);
  const n: TrackNote = { event: e.kind as TrackNote["event"], track, kind: trackKind(track), reason: safeReason(e.error ?? e.reason ?? "none"), action: safeAction(e.action) };
  if (e.kind === "manifest_applied") n.names = Array.isArray(e.names) ? e.names.map(safeTrack) : [];
  if (e.kind === "accepted") n.epoch = typeof e.epoch === "string" && /^[A-Za-z0-9._:-]{1,80}$/.test(e.epoch) ? e.epoch : "other";
  return n;
}

/** One console line for a note. Quiet events (a track reopened, a stream accepted, a manifest) have none. */
export function noteLine(label: string, n: TrackNote): string | undefined {
  if (QUIET.has(n.event)) return undefined;
  const who = /^[A-Za-z0-9_-]{1,80}$/.test(label) ? label : "unnamed";
  return `call: remote ${who} ${n.event}${n.track ? ` track=${n.track}` : ""} reason=${n.reason}${n.action === "none" ? "" : ` next=${n.action}`}`;
}

// ---------- remote tracks ----------
/** A track with a failure and no evidence of recovery is called reconnecting for this long. */
export const RECONNECT_SHOWN_MS = 10_000;
/**
 * For the rendition shown on the tile: this many samples with a newly painted picture, counted
 * after the bridge delivered a frame of the track following its failure, confirm recovery. One
 * would do in principle; two leaves out a single picture that was already waiting to be painted.
 */
export const PAINTS_TO_CONFIRM = 2;
/** The manifest's track name (manifest.ts `MANIFEST`). */
const MANIFEST = "bridge.tracks";

/** One track as the bridge has it (bridge.ts `TrackState`); only these fields are read. */
export interface TrackStateLike {
  readonly name: string;
  readonly phase: string;
  readonly deliveredAt?: number | undefined;
  /** Subscriptions of this name in a row that timed out waiting to start. */
  readonly startTimeouts?: number | undefined;
  readonly failure?: { readonly error?: string; readonly action?: string; readonly at: number } | undefined;
}

/** One sample of a person's reader, taken with the video sample and after every report. */
export interface TracksSample {
  /** `DecryptBridge.tracks`. Empty with no accepted stream; undefined where the reader has none to read. */
  tracks: readonly TrackStateLike[] | undefined;
  /** `DecryptBridge.manifestRetryAt` is set: the list of tracks itself waits for a retry. */
  manifestWaiting: boolean;
  /** The track name of the rendition on the tile, when known. */
  selected?: string | undefined;
  /** The tile is on screen in a shown tab (the video sample's `visible`). */
  visible: boolean;
  /** A picture is on the tile (the video sample's `painted` is set). */
  picture: boolean;
  /** `PeerVideo.paints`. */
  paints: number;
}

export interface TrackTrouble {
  kind: TrackKind;
  code: TrackCode;
  reason: string;
}

interface Memory {
  /** `failure.at` this memory is about (bridge clock). Another value is another failure. */
  failureAt: number;
  /** The failure's checked reason, kept because the bridge's row can lose it (see "kept" below). */
  reason: string;
  /** Page clock when the page first saw this failure, or the first of a run with no recovery between. */
  seenAt: number;
  /** For the track on the tile, once a delivery after the failure was seen: the paint count last seen, and how many counted. */
  tile?: { paints: number; confirmed: number };
  recovered: boolean;
}
type Shown = { kind: TrackKind; state: "reconnecting" | "starting" | "waiting" | "failed"; reason: string; at: number };

/**
 * The tracks of one person that are not known to be playing as subscribed (finding 5).
 *
 * Read from the bridge's state for each track, sample by sample:
 *   ended                          failed: the reader will not read it again in this stream.
 *   retrying                       waiting: the reader holds off until its retry time.
 *   no subscription (opening, parked, or not in the state at all) and a refusal was reported
 *                                  failed; waiting when the refusal is `retry_wait`.
 *   parked, no refusal             not listed by the person any more: nothing is expected.
 *   opening or starting, failure   reconnecting: a replacement subscription is being set up;
 *                                  starting once two subscriptions in a row timed out: one is
 *                                  open now and has not started. Nothing is scheduled then, so
 *                                  this is not called waiting to retry.
 *   idle or reading, failure       recovered or not, by evidence, as below.
 *   no failure in this stream      nothing to say, whatever the phase.
 * A refusal is forgotten when the track is seen subscribed, when a manifest no longer lists it,
 * and when a stream is accepted (a refusal that still holds is then reported again).
 *
 * Recovery is evidence about that track and no other: the bridge delivered a frame of it after
 * the failure (`deliveredAt > failure.at`, both on the bridge's clock). For the rendition on a
 * visible tile it also takes pictures painted after that delivery was seen; while the player has
 * not chosen a rendition yet, that holds for every picture track. A camera never
 * clears a screen share, video never clears audio, and a catalog clears itself only when a
 * catalog frame was delivered after its own failure. A track that is not on a visible tile
 * (another rendition, a tile off screen, a hidden tab, audio) has delivery as its only evidence.
 *
 * A failure is kept until that evidence, by stream and track name (review of the repair, P1). The
 * bridge's own record of it does not last that long: when the connection is replaced, the list of
 * tracks is empty for a while and the same stream then comes back with new rows that carry no
 * failure. So a failure with no recovery is remembered here across rows that are missing or have
 * lost it, and is given up only when
 *   - a frame of the track is delivered after it (and painted, on the tile),
 *   - the person no longer lists the track (a manifest without it, or a parked row), or
 *   - another stream is accepted (`accepted` with another epoch): its tracks start over.
 *
 * The player's choice of rendition is not what it paints (pinned watch/src/video/decoder.ts: the
 * outgoing rendition keeps painting until the chosen one has a decoded picture that has caught
 * up), and the pin does not say which one a picture came from: the rendition being painted is a
 * private field. Frames the bridge delivers are no evidence either. They are what reaches the
 * decoder, not what it could decode, and a chosen track can go on delivering while the outgoing
 * one goes on painting (review of the second repair, P1, mjolnir-hqdn.6). So when the choice
 * changes from one rendition to another while a picture is on the tile, no picture counts for
 * the chosen track, however many of its frames are delivered, until the tile has had no picture:
 * with nothing on the tile no outgoing rendition is being painted, and what is painted next is
 * the chosen one's. Until then the track is not seen to recover, and is said to be exactly that.
 * (The track that was chosen before is then off the tile, where its own delivery is its evidence.)
 *
 * Nothing ends because time passed, a track was reopened, or the same stream was accepted again.
 * Without evidence a subscribed track stays reconnecting for RECONNECT_SHOWN_MS and is then
 * `unconfirmed`: it had a problem and has not been seen to recover, which is also what a muted or
 * idle track looks like, so the text says exactly that. The time runs from the first failure of
 * a run with no recovery between, so a track that fails again and again does not start over as
 * reconnecting each time.
 */
export class PeerTracks {
  #memory = new Map<string, Memory>();
  /** Refusals reported for a track with no subscription open, by track name. */
  #refused = new Map<string, string>();
  #shown: Shown[] = [];
  #manifestRefused: string | undefined;
  #manifestWaiting = false;
  /** The stream the memory is about (`accepted`). */
  #epoch: string | undefined;
  /**
   * The player's choice at the last sample, and whether it changed while a picture was on the tile
   * and that picture has not gone since: then it is not known which rendition is being painted.
   */
  #selected: string | undefined;
  #switching = false;

  report(_now: number, n: TrackNote): void {
    switch (n.event) {
      case "accepted":
        // The same stream accepted again keeps its failures: its new rows have none on record,
        // and nothing was delivered. Another stream has none.
        if (this.#epoch !== undefined && n.epoch !== this.#epoch) this.#memory.clear();
        this.#epoch = n.epoch;
        this.#manifestRefused = undefined;
        this.#refused.clear();
        return;
      case "manifest_applied":
        this.#manifestRefused = undefined;
        for (const name of [...this.#refused.keys()]) if (!n.names?.includes(name)) this.#refused.delete(name);
        // Withdrawn by the person: nothing is expected of it any more.
        for (const name of [...this.#memory.keys()]) if (!n.names?.includes(name)) this.#memory.delete(name);
        return;
      case "track_refused":
        if (n.track === MANIFEST) {
          if (n.reason !== "retry_wait") this.#manifestRefused = n.reason;
        } else if (n.track !== "" && n.track !== "unnamed") this.#refused.set(n.track, n.reason);
        return;
    }
  }

  sample(now: number, s: TracksSample): void {
    this.#manifestWaiting = s.manifestWaiting;
    // Whatever was painted up to a change from one rendition to another was the other one's. With
    // no rendition chosen the player paints none, so a first choice is no such change.
    const handoff = s.selected !== undefined && this.#selected !== undefined && s.selected !== this.#selected;
    this.#selected = s.selected;
    // Pictures painted since the last sample were painted while it was not known whose they are,
    // if it was not known at that sample. That includes the sample that finds the tile empty:
    // what was painted before it emptied may still have been the outgoing rendition's. (The
    // sample in which the choice changes needs no rule: the chosen track is first on the tile
    // in it, and a track's first sample on the tile counts nothing.)
    const unknown = this.#switching;
    if (!s.picture || !s.visible) this.#switching = false;
    else if (handoff) this.#switching = true;
    const shown: Shown[] = [];
    const seen = new Set<string>();
    for (const t of s.tracks ?? []) {
      const name = safeTrack(t.name);
      if (name === "" || name === "unnamed" || seen.has(name)) continue;
      seen.add(name);
      const kind = trackKind(name);
      if (t.phase === "idle" || t.phase === "starting" || t.phase === "reading" || t.phase === "retrying") this.#refused.delete(name);
      const refused = this.#refused.get(name);
      const failureAt = typeof t.failure?.at === "number" ? t.failure.at : undefined;
      let mem = this.#memory.get(name);
      if (failureAt === undefined) {
        // No failure on the row. One that was never seen to recover is kept: the row is new.
        if (mem?.recovered) {
          this.#memory.delete(name);
          mem = undefined;
        }
      } else if (!mem || mem.failureAt !== failureAt) {
        mem = { failureAt, reason: safeReason(t.failure?.error ?? "none"), seenAt: mem && !mem.recovered ? mem.seenAt : now, recovered: false };
        this.#memory.set(name, mem);
      }
      const reason = mem?.reason ?? "none";
      const starting = (): Shown => ({ kind, state: (t.startTimeouts ?? 0) >= 2 ? "starting" : "reconnecting", reason, at: now });
      switch (t.phase) {
        case "ended":
          shown.push({ kind, state: "failed", reason: "exhausted", at: now });
          break;
        case "retrying":
          shown.push({ kind, state: "waiting", reason: mem ? reason : "retry_wait", at: now });
          break;
        case "opening":
        case "parked":
          if (refused !== undefined) shown.push({ kind, state: refused === "retry_wait" ? "waiting" : "failed", reason: refused, at: now });
          else if (t.phase === "parked") this.#memory.delete(name);
          else if (mem) shown.push(starting());
          break;
        case "starting":
          if (mem) shown.push(starting());
          break;
        case "idle":
        case "reading": {
          if (!mem || mem.recovered) break;
          if (typeof t.deliveredAt === "number" && t.deliveredAt > mem.failureAt) {
            // The rendition on the tile; or, while the player has chosen none yet, any picture track.
            const onTile = s.selected === undefined ? kind === "video" || kind === "screen" : name === s.selected;
            if (onTile && s.visible) {
              const tile = (mem.tile ??= { paints: s.paints, confirmed: 0 });
              // Newly painted pictures, where they can only be this track's. Otherwise none counts,
              // and the count starts from here.
              if (!unknown) tile.confirmed += Math.max(0, s.paints - tile.paints);
              tile.paints = s.paints;
              if (tile.confirmed >= PAINTS_TO_CONFIRM) mem.recovered = true;
            } else mem.recovered = true;
          } else delete mem.tile;
          if (!mem.recovered) shown.push({ kind, state: "reconnecting", reason, at: mem.seenAt });
          break;
        }
        // Any phase this page does not know: nothing is said.
      }
    }
    for (const [name, mem] of [...this.#memory]) {
      if (seen.has(name)) continue;
      // The row is gone. A failure that was not seen to recover is still what is known about the
      // track, until the stream says otherwise. (A refusal reported for the name outranks it below.)
      if (!mem.recovered) shown.push({ kind: trackKind(name), state: "reconnecting", reason: mem.reason, at: mem.seenAt });
    }
    // A listed name the reader was refused has no state at all: only the report says so.
    for (const [name, refused] of this.#refused) if (!seen.has(name)) shown.push({ kind: trackKind(name), state: refused === "retry_wait" ? "waiting" : "failed", reason: refused, at: now });
    this.#shown = shown;
  }

  /** Current trouble, one entry per kind (the worst), in a fixed order. */
  current(now: number): TrackTrouble[] {
    const rank: Record<TrackCode, number> = { peer_track_reconnecting: 1, peer_track_starting: 2, peer_track_waiting: 3, peer_track_unconfirmed: 4, peer_track_failed: 5 };
    const worst = new Map<TrackKind, TrackTrouble>();
    const add = (kind: TrackKind, code: TrackCode, reason: string) => {
      const had = worst.get(kind);
      if (!had || rank[code] > rank[had.code]) worst.set(kind, { kind, code, reason });
    };
    for (const t of this.#shown) {
      // Only a subscribed track with no evidence either way carries a time; for the others `at` is the sample's.
      const code: TrackCode =
        t.state === "failed" ? "peer_track_failed" : t.state === "waiting" ? "peer_track_waiting" : t.state === "starting" ? "peer_track_starting" : now - t.at > RECONNECT_SHOWN_MS ? "peer_track_unconfirmed" : "peer_track_reconnecting";
      add(t.kind, code, t.reason);
    }
    if (this.#manifestRefused !== undefined) add("stream", "peer_track_failed", this.#manifestRefused);
    else if (this.#manifestWaiting) add("stream", "peer_track_waiting", "retry_wait");
    return (["audio", "video", "screen", "stream"] as const).flatMap((k) => worst.get(k) ?? []);
  }
}
