// C5 shared vectors in a browser: the pinned @moq/e2ee vectors.test.ts (moq 4a6f522), unmodified,
// against the pinned primitives and the exact draft JSON, whose sha256 is computed here in-page.
import { cases, expects as count } from "./bun-test-shim.ts";
import * as shim from "./bun-test-shim.ts";

const hex = (b: ArrayBuffer) => Array.from(new Uint8Array(b), (x) => x.toString(16).padStart(2, "0")).join("");
const fetched: { url: string; sha256: string; bytes: number }[] = [];
(globalThis as any).Bun = {
  file: (url: URL | string) => ({
    async json() {
      const res = await fetch(url);
      if (!res.ok) throw new Error(`fetch ${url}: ${res.status}`);
      const bytes = await res.arrayBuffer();
      fetched.push({ url: String(url).replace(location.origin, ""), sha256: hex(await crypto.subtle.digest("SHA-256", bytes)), bytes: bytes.byteLength });
      return JSON.parse(new TextDecoder().decode(bytes));
    },
  }),
};

(window as any).runVectors = async () => {
  const out: any = { secure: isSecureContext, ua: navigator.userAgent, json: fetched, tests: [] };
  try {
    await import("./js/e2ee/src/vectors.test.ts");
  } catch (e) {
    out.loadError = String((e as Error)?.stack ?? e);
    return out;
  }
  for (const c of cases) {
    try {
      await c.fn();
      out.tests.push({ name: c.name, ok: true });
    } catch (e) {
      out.tests.push({ name: c.name, ok: false, error: String((e as Error)?.message ?? e) });
    }
  }
  out.pass = out.tests.filter((t: any) => t.ok).length;
  out.fail = out.tests.length - out.pass;
  out.expects = (shim as any).expects ?? count;
  return out;
};
(window as any).ready = true;
