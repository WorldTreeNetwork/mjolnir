// SPDX-License-Identifier: AGPL-3.0-or-later
// Protected call page UI (amendment §1, §3, §5). Loaded by boot.ts only after the URL is scrubbed.
// State is surfaced in the DOM (`data-state`, `data-code`) for people and for acceptance drivers;
// there are no window diagnostics. Text comes from copy.ts. Inputs holding pasted credentials are
// cleared as soon as they are read.
import { admitInvite, sameCallKey, startOwnerCall, type GuestCredential, type OwnerCall } from "../call/credential.ts";
import { parseOwnerMint, type OwnerMint } from "../call/owner-token.ts";
import { OwnerInvites } from "../call/owner-invites.ts";
import { Admission } from "../call/admission.ts";
import { parseRelays } from "../call/relay-config.ts";
import type { StartState } from "../call/bootstrap.ts";
import type { AudioCode, DevicePhase, OutgoingState, VideoCode, VideoReason } from "../call/media-state.ts";
import { JOIN_NOTICE, SECURITY_NOTE, MINT_HELP, deviceButton, deviceLine, text, trackText, type LimitCode, type PeerCode, type StatusCode } from "./copy.ts";
import { CallSession } from "./call-session.ts";
import { PeerTracks, PeerVideo, safeTrack, type PeerVideoCode } from "./peer-view.ts";

const nowSec = () => Math.floor(Date.now() / 1000);
const b64url = (b: Uint8Array) => btoa(String.fromCharCode(...b)).replaceAll("+", "-").replaceAll("/", "_").replace(/=+$/, "");
const randomId = (n: number) => b64url(crypto.getRandomValues(new Uint8Array(n))).replace(/[^A-Za-z0-9_-]/g, "").slice(0, n + 4);

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

function readAndClear(input: HTMLTextAreaElement | HTMLInputElement): string {
  const v = input.value.trim();
  input.value = "";
  return v;
}

interface Ctx {
  root: HTMLElement;
  relays: string[];
  owner?: OwnerCall;
  ownerMint?: OwnerMint;
  /** The owner's invitations (issued labels), shared by the ready and in-call views (R8). */
  invites?: OwnerInvites;
  session?: CallSession;
  admission?: Admission;
  guest?: GuestCredential;
  countdown?: number;
  /** UI attempt authority: bumped on leave/end/replacement; a continuation from an older epoch stops. */
  epoch: number;
  ending?: boolean;
}

/** Capture the context epoch before an await; the returned check is false once the context moved on. */
function fence(ctx: Ctx): () => boolean {
  const e = ctx.epoch;
  return () => ctx.epoch === e && !ctx.ending;
}

export async function start(root: HTMLElement, startState: StartState) {
  const meta = document.querySelector('meta[name="mjolnir-call-relays"]')?.getAttribute("content");
  const relays = parseRelays(meta);
  const ctx: Ctx = { root, relays: relays.ok ? relays.relays : [], epoch: 0 };
  root.replaceChildren();
  if (!relays.ok) return render(ctx, "relay_config_invalid");
  if (startState.kind === "guest") {
    ctx.guest = startState.credential;
    return renderGuest(ctx);
  }
  // An invalid invite never reaches here (bootstrap's recovery surface handles it, R6).
  return renderHome(ctx, startState.kind === "invite_error" ? startState.error : "invite_needed");
}

function render(ctx: Ctx, state: StatusCode, ...body: Node[]) {
  ctx.root.dataset.state = state;
  ctx.root.replaceChildren(el("p", { class: "note", id: "security-note" }, SECURITY_NOTE), el("p", { id: "status", "data-code": state }, text(state)), ...body);
}

function status(ctx: Ctx, code: StatusCode) {
  const s = ctx.root.querySelector<HTMLElement>("#status");
  if (s) {
    s.dataset.code = code;
    s.textContent = text(code);
  }
}

// ---- no credential: owner start, or guest paste ----
function renderHome(ctx: Ctx, state: StatusCode) {
  const startBtn = el("button", { id: "start-call", type: "button" }, "Start a protected call");
  const paste = el("textarea", { id: "invite-paste", rows: "3", autocomplete: "off", spellcheck: "false", placeholder: "Paste an invite" });
  const join = el("button", { id: "invite-join", type: "button" }, "Use invite");
  startBtn.addEventListener("click", () => {
    ctx.owner = startOwnerCall(crypto.subtle, (b) => crypto.getRandomValues(b));
    renderOwner(ctx, randomId(12), `host-${randomId(6)}`);
  });
  join.addEventListener("click", async () => {
    const live = fence(ctx);
    let frag = readAndClear(paste);
    const hash = frag.indexOf("#");
    if (hash >= 0) frag = frag.slice(hash + 1);
    const r = await admitInvite(frag, crypto.subtle);
    frag = "";
    if (!live() || ctx.guest || ctx.owner) return; // context moved on (or a credential is already active)
    if (!r.ok) return status(ctx, r.error);
    ctx.guest = r.credential;
    renderGuest(ctx);
  });
  render(ctx, state, el("section", {}, startBtn), el("section", {}, paste, join));
}

// ---- owner: self admission, then guest invites ----
function renderOwner(ctx: Ctx, room: string, label: string) {
  const cmd = el("code", { id: "owner-mint-cmd" }, MINT_HELP(room, label));
  const paste = el("textarea", { id: "owner-mint-paste", rows: "4", autocomplete: "off", spellcheck: "false", placeholder: "Paste the JSON output" });
  const accept = el("button", { id: "owner-mint-accept", type: "button" }, "Use my admission");
  accept.addEventListener("click", () => {
    if (!ctx.owner) return;
    const r = parseOwnerMint(readAndClear(paste), { nowSec: nowSec(), label, ...(ctx.ownerMint ? { root: ctx.ownerMint.root } : {}) });
    if (!r.ok) return status(ctx, r.error);
    ctx.ownerMint = r.mint;
    ctx.admission = new Admission("owner", { token: r.mint.token, exp: r.mint.expires, root: r.mint.root, label: r.mint.label });
    renderOwnerReady(ctx);
  });
  const leave = leaveButton(ctx);
  render(ctx, "owner_setup", el("p", {}, "Run this with your Mjolnir login, then paste the JSON it prints:"), cmd, paste, accept, leave);
}

/** The owner's guest-invite composer; the same instance and private owner key in both views (R8). */
function inviteSection(ctx: Ctx, inv: OwnerInvites, room: string): HTMLElement {
  const cmd = el("code", { id: "guest-mint-cmd" }, MINT_HELP(room, inv.label));
  const paste = el("textarea", { id: "guest-mint-paste", rows: "4", autocomplete: "off", spellcheck: "false", placeholder: "Paste the guest's JSON output" });
  const make = el("button", { id: "guest-invite-make", type: "button" }, "Create invite link");
  const out = el("textarea", { id: "guest-invite-out", rows: "3", readonly: "", autocomplete: "off", spellcheck: "false" });
  const copy = el("button", { id: "guest-invite-copy", type: "button", disabled: "" }, "Copy link");
  make.addEventListener("click", () => {
    if (ctx.invites !== inv) return; // the call ended or was replaced
    const r = inv.compose(readAndClear(paste), nowSec());
    if (!r.ok) return status(ctx, r.error);
    out.value = `${location.origin}/call#${r.fragment}`;
    out.dataset.label = r.label;
    copy.removeAttribute("disabled");
    cmd.textContent = MINT_HELP(room, inv.label); // the next guest gets a new label
  });
  copy.addEventListener("click", () => void navigator.clipboard?.writeText(out.value).catch(() => {}));
  return el(
    "section",
    { id: "owner-invites" },
    el("h2", {}, "Invite a guest"),
    el("p", {}, "Mint a token for each guest label, paste the JSON, and send the link privately:"),
    cmd,
    paste,
    make,
    out,
    copy,
  );
}

function renderOwnerReady(ctx: Ctx) {
  const mint = ctx.ownerMint!;
  ctx.invites ??= new OwnerInvites(ctx.owner!, mint, () => `guest-${randomId(6)}`);
  const invites = inviteSection(ctx, ctx.invites, mint.room);
  const join = el("button", { id: "join", type: "button" }, "Join call");
  join.addEventListener("click", async () => {
    const owner = ctx.owner;
    if (!owner || ctx.session || join.hasAttribute("disabled")) return;
    join.setAttribute("disabled", "");
    const live = fence(ctx);
    let secret: CryptoKey;
    try {
      secret = await owner.handle();
    } catch {
      if (live()) status(ctx, "invite_import_failed");
      join.removeAttribute("disabled");
      return;
    }
    if (!live() || ctx.owner !== owner || ctx.session) return;
    void enterCall(ctx, { secret, kid: owner.kid, owner: mint.owner, room: mint.room, label: mint.label, removedLabels: [] });
  });
  render(
    ctx,
    "owner_ready",
    joinNotice(),
    join,
    invites,
    refreshBox(ctx),
    leaveButton(ctx),
  );
}

// ---- guest ----
function renderGuest(ctx: Ctx) {
  const g = ctx.guest!;
  ctx.admission = new Admission("guest", { token: g.token, exp: g.exp, root: g.root, label: g.label });
  if (ctx.admission.ended(nowSec())) return render(ctx, "call_ended", leaveButton(ctx));
  const join = el("button", { id: "join", type: "button" }, "Join call");
  join.addEventListener("click", () => ctx.session || ctx.guest !== g ? undefined : void enterCall(ctx, { secret: g.secret, kid: g.kid, owner: g.owner, room: g.room, label: g.label, removedLabels: g.removedLabels }));
  render(ctx, "guest_ready", el("p", { id: "deadline" }, ""), joinNotice(), join, refreshBox(ctx), leaveButton(ctx));
  tickDeadline(ctx);
}

/** Said beside every Join button: what joining switches on (mjolnir-hqdn.5). */
const joinNotice = () => el("p", { id: "join-notice", class: "note" }, JOIN_NOTICE);

// ---- in call ----
async function enterCall(ctx: Ctx, p: { secret: CryptoKey; kid: number; owner: string; room: string; label: string; removedLabels: string[] }) {
  if (ctx.session || ctx.ending || !ctx.admission) return; // one session per context
  // Each device's line and button are written by `paint` below, from the session, and by nothing else.
  const videoState = el("p", { id: "video-state" }, "");
  const screenState = el("p", { id: "screen-state" }, "");
  const audioState = el("p", { id: "audio-state" }, "");
  const receiveState = el("p", { id: "audio-receive-state", "data-code": "" }, "");
  // Counters that change twice a second: diagnostics, kept out of the page's live region.
  const peers = el("ul", { id: "peers", "aria-live": "off" });
  // One remote person as the page shows them (mjolnir-rurh.5.3): the reader's facts, whether their
  // video is arriving, and any of their tracks that failed and is not known to have come back.
  interface Peer {
    states: PeerCode[];
    video: PeerVideo;
    videoCode?: PeerVideoCode;
    tracks: PeerTracks;
    /** This page's reader has no room for a new stream of theirs, and has had none for a minute. */
    limit?: LimitCode;
    tile?: HTMLElement;
    caption?: HTMLElement;
    shown?: string;
  }
  const people = new Map<string, Peer>();
  const person = (label: string): Peer => {
    let p = people.get(label);
    if (!p) people.set(label, (p = { states: [], video: new PeerVideo(), tracks: new PeerTracks() }));
    return p;
  };
  const peerFacts = el("ul", { id: "peer-states" });
  /** Rewrites a person's line and tile caption only when what they say changed. */
  const renderPeer = (label: string, p: Peer) => {
    const trouble = p.tracks.current(Date.now());
    const parts = [...p.states.map((c) => text(c)), ...(p.videoCode ? [text(p.videoCode)] : []), ...trouble.map(trackText), ...(p.limit ? [text(p.limit)] : [])];
    const tracks = trouble.map((t) => `${t.kind}:${t.code}`).join(" ");
    const shown = `${p.states.join(" ")}|${p.videoCode ?? ""}|${tracks}|${p.limit ?? ""}`;
    if (p.caption && p.tile) {
      p.tile.dataset.video = p.videoCode ?? "";
      const caption = `${label}${p.videoCode && p.videoCode !== "peer_video_playing" ? ` — ${text(p.videoCode)}` : ""}`;
      if (p.caption.textContent !== caption) p.caption.textContent = caption;
    }
    if (p.shown === shown) return;
    p.shown = shown;
    const li = el("li", { "data-label": label, "data-states": p.states.join(" "), "data-video": p.videoCode ?? "", "data-tracks": tracks, "data-limit": p.limit ?? "" }, `${label}: ${parts.join(" · ")}`);
    const old = peerFacts.querySelector(`[data-label="${CSS.escape(label)}"]`);
    if (old) old.replaceWith(li);
    else peerFacts.append(li);
  };
  const stage = el("div", { id: "stage" });
  // The three buttons show the session's record of what the person switched on (`session.wants`,
  // then its `intent` events). They hold no state of their own: a button that says off and a
  // device that is on cannot come from two copies disagreeing (mjolnir-hqdn.1). What each says in
  // words comes from the session too (`session.devices`, then `device` events; mjolnir-hqdn.5).
  const cam = el("button", { id: "toggle-camera", type: "button" }, "");
  const mic = el("button", { id: "toggle-mic", type: "button" }, "");
  const scr = el("button", { id: "toggle-screen", type: "button" }, "");
  const toggles = { camera: cam, microphone: mic, screen: scr } as const;
  const lines = { camera: videoState, microphone: audioState, screen: screenState } as const;
  const retry = el("button", { id: "retry-video", type: "button" }, "Retry video");
  const reconnect = el("button", { id: "reconnect", type: "button" }, "Reconnect");
  // Shown only after an authenticated newer instance of this label took over (R2); never automatic.
  const resume = el("button", { id: "resume-here", type: "button", hidden: "" }, "Publish from this device again");
  // The owner keeps the invitation action in the call (R8); a guest has none.
  const invites = ctx.invites ? [inviteSection(ctx, ctx.invites, p.room)] : [];
  render(ctx, "connecting", el("p", { id: "deadline" }, ""), videoState, screenState, audioState, receiveState, el("div", { class: "controls" }, cam, mic, scr, retry, reconnect, resume), stage, peers, peerFacts, ...invites, refreshBox(ctx), leaveButton(ctx));
  type Kind = keyof typeof toggles;
  /** What the session last said about each device: what is happening to it, and how its last attempt went. */
  const seen: Record<Kind, { phase: DevicePhase; code: VideoCode | AudioCode; reason?: VideoReason; codec?: string; outgoing?: OutgoingState }> = {
    camera: { phase: "waiting", code: "video_idle" },
    microphone: { phase: "waiting", code: "audio_idle" },
    screen: { phase: "off", code: "video_idle" },
  };
  /**
   * The line and the button of one device, in the words of copy.ts `deviceLine` and `BUTTON_TEXT`.
   * The words follow the phase, so neither can say "off" for a device that is being asked for or
   * held, nor "live" for one that is not announced (the invariant: call/media-state.ts).
   */
  const paint = (kind: Kind) => {
    const { phase, code, reason, codec, outgoing } = seen[kind];
    const node = lines[kind];
    node.dataset.code = code;
    node.dataset.phase = phase;
    // Only the microphone has it: whether this browser is producing its sound (mjolnir-hqdn.3).
    if (outgoing) node.dataset.outgoing = outgoing;
    else delete node.dataset.outgoing;
    node.textContent = deviceLine(kind, phase, code, reason, outgoing);
    if (codec) node.dataset.codec = codec;
    else delete node.dataset.codec;
    toggles[kind].dataset.phase = phase;
    toggles[kind].textContent = deviceButton(kind, phase, outgoing);
  };
  // Session events are fenced by this context's epoch as well as by the session (review 07711e22):
  // none can write into a later home or call view after endCall/replacement moved the epoch.
  const live = fence(ctx);
  const ui =
    <A extends unknown[]>(fn: (...a: A) => void) =>
    (...a: A) => {
      if (live()) fn(...a);
    };
  const session = new CallSession(
    { ...p, admission: ctx.admission!, relays: ctx.relays },
    {
      intent: ui((kind, on) => {
        toggles[kind].setAttribute("aria-pressed", String(on));
        if (kind === "camera") retry.disabled = !on;
      }),
      device: ui((kind, phase) => {
        seen[kind].phase = phase;
        paint(kind);
      }),
      state: ui((code) => {
        ctx.root.dataset.state = code;
        status(ctx, code);
        resume.hidden = !session.superseded;
        resume.disabled = code === "resuming";
      }),
      peer: ui((label, f) => {
        const states: PeerCode[] = [f.playback ? "ready" : f.olderStreamOnly ? "older_stream_only" : "unavailable_retryable"];
        if (f.playback && f.retryable) states.push("unavailable_retryable");
        if (f.metadataDifference) states.push("metadata_difference");
        const p = person(label);
        p.states = states;
        renderPeer(label, p);
      }),
      peerTrack: ui((label, n) => {
        const p = person(label);
        p.tracks.report(Date.now(), n);
        renderPeer(label, p);
      }),
      video: ui((kind, s) => {
        seen[kind] = { phase: seen[kind].phase, code: s.code, reason: s.reason, codec: s.codec };
        paint(kind);
      }),
      audio: ui((s) => {
        seen.microphone = { phase: seen.microphone.phase, code: s.code, outgoing: seen.microphone.outgoing };
        paint("microphone");
      }),
      outgoingAudio: ui((s) => {
        seen.microphone.outgoing = s;
        paint("microphone");
      }),
      receive: ui((code) => {
        receiveState.dataset.code = code;
        receiveState.textContent = text(code);
      }),
      peers: ui((list) => {
        // One sample drives each person's video state and their track trouble. "Playing" is said
        // from pictures painted on the tile; a track's trouble ends on the bridge's evidence for
        // that same track, and for the rendition on the tile on pictures painted after it.
        const now = Date.now();
        const rows: HTMLElement[] = [];
        for (const x of list) {
          const p = person(x.label);
          p.videoCode = p.video.update(now, { offered: x.video, painted: x.painted, visible: x.visible, error: x.renderError || x.decodeError, failures: x.decodeFailures, rendition: x.rendition, retry: x.videoRetry });
          p.tracks.sample(now, { tracks: x.tracks, manifestWaiting: x.manifestWaiting, selected: x.rendition, visible: x.visible, picture: x.painted !== undefined, paints: p.video.paints });
          // What is said is what holds now: whatever still plays goes on, and it is taken back when
          // the reader has room again. Nothing is rebuilt for it (mjolnir-zyuz).
          p.limit = x.readerFull ? (ctx.admission?.role === "owner" ? "peer_limit_host" : "peer_limit_guest") : undefined;
          renderPeer(x.label, p);
          const state = (x.tracks ?? []).map((t) => `${safeTrack(t.name)}:${/^[a-z]{1,12}$/.test(t.phase) ? t.phase : "other"}`).join(" ");
          rows.push(
            el(
              "li",
              { "data-label": x.label, "data-codec": x.codec ?? "", "data-frames": String(x.frames), "data-paints": String(p.video.paints), "data-visible": String(x.visible), "data-rendition": safeTrack(x.rendition), "data-track-state": state },
              `${x.label}: a new picture in ${p.video.paints} samples, ${x.frames} frames received ${x.codec ?? ""}`,
            ),
          );
        }
        peers.replaceChildren(...rows);
      }),
      remoteCanvas: ui((label, canvas) => {
        stage.querySelector(`figure[data-label="${CSS.escape(label)}"]`)?.remove();
        const p = person(label);
        // A new reader for this person starts their video state and their tracks over.
        p.video = new PeerVideo();
        p.tracks = new PeerTracks();
        p.videoCode = p.limit = p.tile = p.caption = undefined;
        if (!canvas) return renderPeer(label, p);
        p.caption = el("figcaption", {}, label);
        p.tile = el("figure", { "data-label": label, "data-video": "" }, canvas, p.caption);
        stage.append(p.tile);
        renderPeer(label, p);
      }),
    },
  );
  ctx.session = session;
  for (const kind of ["camera", "microphone", "screen"] as const) {
    toggles[kind].setAttribute("aria-pressed", String(session.wants[kind]));
    seen[kind].phase = session.devices[kind];
    paint(kind);
  }
  cam.addEventListener("click", () => void session.camera(!session.wants.camera));
  mic.addEventListener("click", () => void session.microphone(!session.wants.microphone));
  scr.addEventListener("click", () => void session.screen(!session.wants.screen));
  // Tries the camera again after a failure. It never switches on a camera the person switched off.
  retry.addEventListener("click", () => void session.retryVideo());
  // Before the first successful join there is no connection to replace: the button joins again
  // (mjolnir-hqdn), so a failed first dial has an exit other than Leave.
  reconnect.addEventListener("click", () => void session.retry());
  resume.addEventListener("click", () => void session.resume());
  tickDeadline(ctx);
  // The session fences every await itself: a leave or expiry during join releases late results.
  await session.join();
}

function tickDeadline(ctx: Ctx) {
  if (ctx.countdown) clearInterval(ctx.countdown);
  const update = () => {
    const d = ctx.root.querySelector<HTMLElement>("#deadline");
    const a = ctx.admission;
    if (!d || !a) return;
    const left = a.secondsLeft(nowSec());
    d.dataset.deadline = String(a.deadline);
    d.textContent = `Call ends in ${Math.floor(left / 60)}:${String(left % 60).padStart(2, "0")}`;
    if (left <= 0) void endCall(ctx, "call_ended");
  };
  update();
  ctx.countdown = window.setInterval(update, 1000);
}

function refreshBox(ctx: Ctx) {
  const paste = el("textarea", { id: "refresh-paste", rows: "2", autocomplete: "off", spellcheck: "false", placeholder: "Paste a refreshed admission" });
  const btn = el("button", { id: "refresh-apply", type: "button" }, "Refresh admission");
  btn.addEventListener("click", async () => {
    const a = ctx.admission;
    if (!a) return;
    const live = fence(ctx);
    const raw = readAndClear(paste);
    let next: { token: string; exp: number; root: string; label: string } | undefined;
    let sameKey = false;
    if (raw.startsWith("{")) {
      if (a.role !== "owner") return status(ctx, "refresh_wrong_key");
      const r = parseOwnerMint(raw, { nowSec: nowSec(), root: a.root, label: a.label });
      if (!r.ok) return status(ctx, r.error);
      next = { token: r.mint.token, exp: r.mint.expires, root: r.mint.root, label: r.mint.label };
      sameKey = true;
    } else {
      const frag = raw.includes("#") ? raw.slice(raw.indexOf("#") + 1) : raw;
      const r = await admitInvite(frag, crypto.subtle);
      if (!live() || ctx.admission !== a) return;
      if (!r.ok) return status(ctx, r.error);
      // Same call key only if same kid AND the actual secrets are equal (R7); a new key is a replacement (C4/I1).
      if (ctx.guest === undefined || r.credential.kid !== ctx.guest.kid) sameKey = false;
      else {
        const eq = await sameCallKey(crypto.subtle, r.credential.secret, ctx.guest.secret);
        if (!live() || ctx.admission !== a) return;
        if (!eq.ok) return status(ctx, eq.error);
        sameKey = eq.same;
      }
      next = { token: r.credential.token, exp: r.credential.exp, root: r.credential.root, label: r.credential.label };
    }
    if (!live() || ctx.admission !== a) return;
    const res = a.refresh(next, nowSec(), sameKey);
    status(ctx, res.ok ? (a.role === "owner" ? "refresh_ok_owner" : "refresh_ok") : res.error);
    tickDeadline(ctx);
  });
  return el("section", { class: "refresh" }, paste, btn);
}

function leaveButton(ctx: Ctx) {
  const b = el("button", { id: "leave", type: "button" }, "Leave");
  b.addEventListener("click", () => void endCall(ctx, "left"));
  return b;
}

async function endCall(ctx: Ctx, state: "left" | "call_ended") {
  if (ctx.ending) return; // leave + expiry together end once
  ctx.ending = true;
  ctx.epoch += 1; // every pending UI continuation (paste, refresh, owner key import) now stops
  if (ctx.countdown) clearInterval(ctx.countdown);
  ctx.countdown = undefined;
  const session = ctx.session;
  ctx.owner?.discard();
  ctx.session = ctx.owner = ctx.ownerMint = ctx.invites = ctx.admission = ctx.guest = undefined;
  for (const t of ctx.root.querySelectorAll<HTMLTextAreaElement>("textarea")) t.value = "";
  // The device lines and buttons go now, not when the session has finished closing: from here on
  // nothing they could say is current, and the session reports nothing more about a device.
  for (const n of ctx.root.querySelectorAll("#video-state, #screen-state, #audio-state, .controls")) n.remove();
  try {
    await session?.leave();
  } finally {
    ctx.ending = false;
    renderHome(ctx, state);
  }
}
