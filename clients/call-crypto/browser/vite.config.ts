// Dev server for the C2 product-bridge browser proof. Same method as the accepted hang-watch 13.1
// harness: pinned @moq/* packages aliased to the source of a `git archive` of moq 4a6f522, served
// by Vite in dev mode. The libav() plugin acts only on production builds, so WebCodecs is used and
// no @moq/libav WASM (Nix) build is required.
import fs from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { defineConfig, type Plugin } from "vite";

const pinJs = process.env.MOQ_PIN_JS ?? path.join(process.env.HOME ?? "", "c2-proof/moq/js");

function pinAliases(): Record<string, string> {
  const alias: Record<string, string> = {};
  for (const name of fs.readdirSync(pinJs)) {
    const metaPath = path.join(pinJs, name, "package.json");
    if (!fs.existsSync(metaPath)) continue;
    const meta = JSON.parse(fs.readFileSync(metaPath, "utf8")) as { exports?: Record<string, string | { import?: string; default?: string }> };
    for (const [key, exp] of Object.entries(meta.exports ?? {})) {
      const file = typeof exp === "string" ? exp : exp?.import || exp?.default;
      if (!file) continue;
      alias[key === "." ? `@moq/${name}` : `@moq/${name}/${key.slice(2)}`] = path.join(pinJs, name, file);
    }
  }
  return alias;
}
const pin = (alias: Record<string, string>): Plugin => ({ name: "pin-moq", enforce: "pre", resolveId: (id) => alias[id] ?? null });

export default defineConfig(async () => {
  const common = path.join(pinJs, "common");
  const { libav } = await import(pathToFileURL(path.join(common, "vite-plugin-libav.ts")).href);
  const { worklet } = await import(pathToFileURL(path.join(common, "vite-plugin-worklet.ts")).href);
  const alias = pinAliases();
  return {
    root: __dirname,
    plugins: [pin(alias), worklet(alias), libav()],
    server: { host: "127.0.0.1", port: Number(process.env.PAGE_PORT ?? 18126), strictPort: true, fs: { allow: [pinJs, path.join(pinJs, ".."), path.join(__dirname, "..")] } },
  };
});
