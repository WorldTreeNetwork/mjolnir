import fs from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { defineConfig, type Plugin } from "vite";

const pinJs = process.env.MOQ_PIN_JS ?? "/Users/dukejones/.cargo/git/checkouts/moq-71b39088639cef96/4a6f522/js";

function pinAliases(): Record<string, string> {
  const alias: Record<string, string> = {};
  for (const name of fs.readdirSync(pinJs)) {
    const pkg = path.join(pinJs, name);
    const metaPath = path.join(pkg, "package.json");
    if (!fs.existsSync(metaPath)) continue;
    const meta = JSON.parse(fs.readFileSync(metaPath, "utf8")) as {
      exports?: Record<string, string | { import?: string; default?: string }>;
    };
    for (const [key, exp] of Object.entries(meta.exports ?? {})) {
      const file = typeof exp === "string" ? exp : exp?.import || exp?.default;
      if (!file) continue;
      const id = key === "." ? `@moq/${name}` : `@moq/${name}/${key.slice(2)}`;
      alias[id] = path.join(pkg, file);
    }
  }
  return alias;
}

function pinPackages(alias: Record<string, string>): Plugin {
  return {
    name: "pin-moq-packages",
    enforce: "pre",
    resolveId(id) {
      return alias[id] ?? null;
    },
  };
}

// libav() is build-only and this proof does not run a production build.
// worklet() is what the dev server needs for the audio graph.
export default defineConfig(async () => {
  const common = path.join(pinJs, "common");
  const { libav } = await import(pathToFileURL(path.join(common, "vite-plugin-libav.ts")).href);
  const { worklet } = await import(pathToFileURL(path.join(common, "vite-plugin-worklet.ts")).href);
  const alias = pinAliases();
  // The audio worklet is bundled by rolldown outside Vite's resolver.
  return {
    plugins: [pinPackages(alias), worklet(alias), libav()],
    server: { host: "127.0.0.1", port: 18125, strictPort: true, fs: { allow: [pinJs, path.join(pinJs, ".."), __dirname] } },
  };
});
