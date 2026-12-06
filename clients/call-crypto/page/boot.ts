// SPDX-License-Identifier: AGPL-3.0-or-later
// The only entry script (amendment §5). It imports nothing with side effects: bootstrap.ts and its
// imports are pure. The application (call session, bridges, Hang, UI) is a dynamic import that runs
// only after the URL is scrubbed and the invite (if any) is validated and imported — or, after an
// invalid invite, only after the person pastes a valid one or chooses to start a new call (R6).
//
// The recovery surface below is plain DOM from this entry graph. Its strings live here (not in
// copy.ts) so the entry chunk keeps no static import; mjolnir-rurh.5 reviews them with copy.ts.
import { bootstrap } from "../call/bootstrap.ts";

const root = document.getElementById("app")!;

const RECOVERY_TEXT: Record<string, string> = {
  invite_invalid: "That invite is not valid. Ask for a new one, or paste it below.",
  invite_unsupported: "That invite is for a different call version. Ask for a new one.",
  invite_import_failed: "This browser could not use that call key.",
};

function h<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string>, text = "") {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.textContent = text;
  return e;
}

void bootstrap(window, {
  subtle: crypto.subtle,
  scrubFailed: () => {
    // Static text only; no application code, no network.
    root.textContent = "This page could not clear the invite from the address bar, so it will not join. Close this tab.";
    root.dataset.state = "bootstrap_scrub_failed";
  },
  invalid: (error, actions) => {
    const status = h("p", { id: "status", "data-code": error }, RECOVERY_TEXT[error] ?? RECOVERY_TEXT.invite_invalid);
    const paste = h("textarea", { id: "invite-paste", rows: "3", autocomplete: "off", spellcheck: "false", placeholder: "Paste an invite" }) as HTMLTextAreaElement;
    const use = h("button", { id: "invite-join", type: "button" }, "Use invite");
    const start = h("button", { id: "start-call", type: "button" }, "Start a protected call");
    let busy = false;
    use.addEventListener("click", async () => {
      if (busy) return;
      busy = true;
      const text = paste.value;
      paste.value = "";
      const err = await actions.paste(text);
      busy = false;
      if (err) {
        status.dataset.code = err;
        status.textContent = RECOVERY_TEXT[err] ?? RECOVERY_TEXT.invite_invalid;
      }
    });
    start.addEventListener("click", () => void actions.startNew());
    root.dataset.state = error;
    root.replaceChildren(status, paste, use, start);
  },
  loadApp: async (start) => {
    const app = await import("./app.ts");
    await app.start(root, start);
  },
});
