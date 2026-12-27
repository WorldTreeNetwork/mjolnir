// SPDX-License-Identifier: AGPL-3.0-or-later
// What the page says about one remote person (mjolnir-rurh.5.3). Pure: no DOM, no timers.
//
// Two things the first production calls could not show (logs/prod-call/2026-12-26.md):
//   * whether the other person's video is arriving. A viewer saw a black box and "Playing." while
//     the sender's browser was sending no video at all;
//   * a subscription that fails to start or keeps being replaced (`track_failed`, `Refused:start`),
//     which the page neither showed nor logged.
// Both are derived here from values the reader already has: the catalog and frame counter of its
// player, and the reports its DecryptBridge already emits. Nothing here changes what is subscribed.
//
// Text that leaves this file for the console is built from fixed words and checked values only.
// A bridge report's `error` may be an Error message from the transport, so it is kept only when
// it is one of the bridge's own `Failure:<code>` or `Refused:<code>` forms.

// ---------- remote video ----------
export type PeerVideoCode = "peer_video_off" | "peer_video_waiting" | "peer_video_playing" | "peer_video_stalled";
/** No new picture for this long, after one had played, is "stalled". */
export const VIDEO_STALL_MS = 3_000;

/** Follows one person's video from the reader's half-second samples. */
export class PeerVideo {
  #frames = 0;
  #advancedAt: number | undefined;

  /**
   * `offered`: the person's catalog lists an enabled video rendition; undefined before any catalog.
   * `frames`: pictures decoded so far. Returns undefined while there is no catalog to judge by.
   */
  update(now: number, offered: boolean | undefined, frames: number): PeerVideoCode | undefined {
    if (frames !== this.#frames) {
      if (frames > 0) this.#advancedAt = now;
      this.#frames = frames;
    }
    if (offered === undefined) return undefined;
    if (!offered) {
      this.#advancedAt = undefined;
      return "peer_video_off";
    }
    if (this.#advancedAt === undefined) return "peer_video_waiting";
    return now - this.#advancedAt <= VIDEO_STALL_MS ? "peer_video_playing" : "peer_video_stalled";
  }
}

// ---------- remote tracks ----------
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

export type TrackCode = "peer_track_reconnecting" | "peer_track_waiting" | "peer_track_silent" | "peer_track_failed";
export type TrackKind = "audio" | "video" | "screen" | "stream";
/** One checked report: every shown field is a fixed word or matches a narrow pattern. */
export interface TrackNote {
  event: "track_failed" | "track_refused" | "track_exhausted" | "track_reopened" | "accepted" | "manifest_applied" | "probe_failed" | "probe_timeout" | "probe_refused" | "manifest_refused";
  /** The track name, or "" for a report about the whole stream. */
  track: string;
  kind: TrackKind;
  reason: string;
  action: string;
  /** `accepted` only: the stream's epoch. Compared with the previous one, never shown or logged. */
  epoch?: string;
  /** `manifest_applied` only: the track names the person now lists, each checked like `track`. */
  names?: string[];
}

const NOTED = new Set<string>(["track_failed", "track_refused", "track_exhausted", "track_reopened", "accepted", "manifest_applied", "probe_failed", "probe_timeout", "probe_refused", "manifest_refused"]);
/** Reports that are not trouble: they only change what is shown, and have no console line. */
const QUIET = new Set<string>(["track_reopened", "accepted", "manifest_applied"]);
const word = (s: unknown, fallback: string) => (typeof s === "string" && /^[A-Za-z0-9_]{1,40}$/.test(s) ? s : fallback);
/** A bridge error name: its own typed forms pass, any other text (an Error message) does not. */
export const safeReason = (s: unknown): string => (typeof s === "string" && /^(Failure|Refused):[A-Za-z0-9_]{1,40}$/.test(s) ? s : word(s, "other"));
/** Track names come from the other person's manifest: show only plain ones. */
export const safeTrack = (s: unknown): string => (typeof s === "string" && /^[A-Za-z0-9._/-]{1,64}$/.test(s) ? s : s === undefined ? "" : "unnamed");
export const trackKind = (name: string): TrackKind => (name.startsWith("audio") ? "audio" : name.startsWith("video") ? "video" : name.startsWith("screen") ? "screen" : "stream");

/** The part of a bridge report the page shows or logs, checked; undefined for every other report. */
export function note(e: ReaderReport): TrackNote | undefined {
  if (!NOTED.has(e.kind)) return undefined;
  const track = safeTrack(e.track);
  const n: TrackNote = { event: e.kind as TrackNote["event"], track, kind: trackKind(track), reason: safeReason(e.error ?? e.reason ?? "none"), action: word(e.action, "none") };
  if (e.kind === "accepted" && typeof e.epoch === "string") n.epoch = e.epoch;
  if (e.kind === "manifest_applied") n.names = Array.isArray(e.names) ? e.names.map(safeTrack) : [];
  return n;
}

/** One console line for a note. Quiet events (a track reopened, a stream accepted, a manifest) have none. */
export function noteLine(label: string, n: TrackNote): string | undefined {
  if (QUIET.has(n.event)) return undefined;
  const who = /^[A-Za-z0-9_-]{1,80}$/.test(label) ? label : "unnamed";
  return `call: remote ${who} ${n.event}${n.track ? ` track=${n.track}` : ""} reason=${n.reason}${n.action === "none" ? "" : ` next=${n.action}`}`;
}

/** A replaced subscription is called reconnecting for this long after it was started. */
export const RECONNECT_SHOWN_MS = 10_000;
/** A subscription waiting for its retry time is called waiting for this long without news. */
export const WAITING_SHOWN_MS = 120_000;
/**
 * Media counted this soon after a failure may have been received before it (the player's buffer),
 * so it is not taken as a sign of recovery.
 */
export const SETTLE_MS = 2_000;

export interface TrackTrouble {
  kind: TrackKind;
  code: TrackCode;
  reason: string;
}

/**
 * The tracks of one person that are not known to be playing as subscribed.
 *
 * What starts trouble, from the reader's reports:
 *   track_failed, next=resubscribe          reconnecting: a replacement subscription was started.
 *   track_failed, any other next            waiting: the reader holds off until its retry time.
 *   track_refused, reason=retry_wait        waiting, the same.
 *   track_refused (other), track_exhausted  failed: the reader will not subscribe it again by itself.
 *
 * What ends it. The bridge has no report for a retry that worked, and a retry is not certain to
 * happen at all (mjolnir-a8tt: a pending retry can be left stranded when the same stream is
 * accepted again). So nothing here ends because time passed. Trouble ends only when
 *   - media of that kind is counted after the failure (`media`): audio bytes, video pictures;
 *   - the person's manifest no longer lists the track, or the track is the manifest itself, which
 *     has just been applied (`manifest_applied`);
 *   - the person stops offering that kind (`withdrawn`: their catalog lists no video);
 *   - a stream with another epoch is accepted: every track starts over on a new stream.
 * Until then reconnecting and waiting turn into "silent" after their time: nothing has arrived since
 * the failure. A track reopened, or the same stream accepted again, restarts the reconnecting time
 * and ends nothing. Kinds with no counter on this page ("screen", and "stream" tracks other than
 * the manifest) therefore stay shown until the manifest or a new stream says otherwise.
 */
export class PeerTracks {
  #by = new Map<string, TrackTrouble & { at: number; base?: number }>();
  #epoch: string | undefined;

  report(now: number, n: TrackNote): void {
    const set = (code: TrackCode, reason: string) => void this.#by.set(n.track, { kind: n.kind, code, reason, at: now });
    const restart = (t: TrackTrouble & { at: number; base?: number }) => Object.assign(t, { code: "peer_track_reconnecting", at: now, base: undefined });
    switch (n.event) {
      case "accepted":
        if (n.epoch !== undefined && n.epoch === this.#epoch) for (const t of this.#by.values()) restart(t);
        else this.#by.clear();
        this.#epoch = n.epoch;
        return;
      case "manifest_applied":
        for (const name of [...this.#by.keys()]) if (!n.names?.includes(name)) this.#by.delete(name);
        return;
      case "track_reopened": {
        const t = this.#by.get(n.track);
        if (t) restart(t);
        return;
      }
      case "track_failed":
        return set(n.action === "resubscribe" ? "peer_track_reconnecting" : "peer_track_waiting", n.reason);
      case "track_refused":
        return set(n.reason === "retry_wait" ? "peer_track_waiting" : "peer_track_failed", n.reason);
      case "track_exhausted":
        return set("peer_track_failed", "exhausted");
    }
  }

  /**
   * A running count of media of one kind (bytes or pictures; it only has to grow when media
   * arrives). Trouble of that kind ends when the count grows between two samples that were both
   * taken SETTLE_MS or more after the failure.
   */
  media(now: number, kind: TrackKind, count: number): void {
    for (const [name, t] of this.#by) {
      if (t.kind !== kind || now - t.at < SETTLE_MS) continue;
      if (t.base === undefined || count < t.base) t.base = count;
      else if (count > t.base) this.#by.delete(name);
    }
  }

  /** The person no longer offers this kind at all: nothing of it is expected. */
  withdrawn(kind: TrackKind): void {
    for (const [name, t] of this.#by) if (t.kind === kind) this.#by.delete(name);
  }

  /** Current trouble, one entry per kind (the worst), in a fixed order. */
  current(now: number): TrackTrouble[] {
    const rank: Record<TrackCode, number> = { peer_track_reconnecting: 1, peer_track_waiting: 2, peer_track_silent: 3, peer_track_failed: 4 };
    const worst = new Map<TrackKind, TrackTrouble>();
    for (const t of this.#by.values()) {
      const age = now - t.at;
      const late = (t.code === "peer_track_reconnecting" && age > RECONNECT_SHOWN_MS) || (t.code === "peer_track_waiting" && age > WAITING_SHOWN_MS);
      const code: TrackCode = late ? "peer_track_silent" : t.code;
      const seen = worst.get(t.kind);
      if (!seen || rank[code] > rank[seen.code]) worst.set(t.kind, { kind: t.kind, code, reason: t.reason });
    }
    return (["audio", "video", "screen", "stream"] as const).flatMap((k) => worst.get(k) ?? []);
  }
}
