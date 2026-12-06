// SPDX-License-Identifier: AGPL-3.0-or-later
// The only entry script (amendment §5). It imports nothing with side effects: bootstrap.ts and its
// imports are pure. The application (call session, bridges, Hang, UI) is a dynamic import that runs
// only after the URL is scrubbed and the invite (if any) is validated and imported.
import { bootstrap } from "../call/bootstrap.ts";

const root = document.getElementById("app")!;

void bootstrap(window, {
  subtle: crypto.subtle,
  scrubFailed: () => {
    // Static text only; no application code, no network.
    root.textContent = "This page could not clear the invite from the address bar, so it will not join. Close this tab.";
    root.dataset.state = "bootstrap_scrub_failed";
  },
  loadApp: async (start) => {
    const app = await import("./app.ts");
    await app.start(root, start);
  },
});
