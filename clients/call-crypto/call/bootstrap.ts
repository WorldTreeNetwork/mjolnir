// SPDX-License-Identifier: AGPL-3.0-or-later
// The single bootstrap sequence (amendment §5, PARENT A5). This module and its imports are pure:
// nothing here touches the network, storage, media or timers, and the application (call session,
// bridges, UI) is loaded only by the injected `loadApp` AFTER the steps below.
//
//   1. capture location.hash synchronously;
//   2. immediately, synchronously replaceState to the canonical "/call" — for EVERY load, malformed
//      invites included — and verify the hash and query are gone; on failure: bootstrap_scrub_failed,
//      no application import, no connect;
//   3. parse and validate bounded canonical fields (invite.ts);
//   4. import a non-extractable key, zeroing the temporary bytes in `finally` (credential.ts);
//   5. only then load the application with a secret-free start state.
import { admitInvite, type GuestCredential, type ImportError, type Subtle } from "./credential.ts";

export const CANONICAL_PATH = "/call";

export interface BootWindow {
  location: { readonly hash: string; readonly search: string; readonly pathname: string };
  history: { replaceState(data: unknown, unused: string, url: string): void };
}

export type StartState =
  | { kind: "invite_needed" }
  | { kind: "invite_error"; error: ImportError }
  | { kind: "guest"; credential: GuestCredential };

export type BootOutcome = { kind: "bootstrap_scrub_failed" } | StartState;

/** Steps 1–2. Returns the captured fragment (without '#') only if the URL is verifiably clean. */
export function captureAndScrub(win: BootWindow): { ok: true; fragment: string } | { ok: false } {
  const raw = win.location.hash;
  try {
    win.history.replaceState(null, "", CANONICAL_PATH);
  } catch {
    return { ok: false };
  }
  if (win.location.hash !== "" || win.location.search !== "" || win.location.pathname !== CANONICAL_PATH) return { ok: false };
  return { ok: true, fragment: raw.startsWith("#") ? raw.slice(1) : raw };
}

export async function bootstrap(win: BootWindow, deps: { subtle: Subtle; loadApp: (start: StartState) => Promise<void> | void; scrubFailed: () => void }): Promise<BootOutcome> {
  const scrubbed = captureAndScrub(win);
  if (!scrubbed.ok) {
    deps.scrubFailed();
    return { kind: "bootstrap_scrub_failed" };
  }
  let start: StartState;
  if (scrubbed.fragment === "") start = { kind: "invite_needed" };
  else {
    const admitted = await admitInvite(scrubbed.fragment, deps.subtle);
    start = admitted.ok ? { kind: "guest", credential: admitted.credential } : { kind: "invite_error", error: admitted.error };
  }
  await deps.loadApp(start);
  return start;
}
