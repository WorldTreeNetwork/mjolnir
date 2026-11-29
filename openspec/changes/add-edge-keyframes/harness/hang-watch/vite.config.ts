import fs from "node:fs";
import path from "node:path";
import { defineConfig, type Plugin } from "vite";
import { libav } from "/Users/dukejones/.cargo/git/checkouts/moq-71b39088639cef96/4a6f522/js/common/vite-plugin-libav.ts";
import { worklet } from "/Users/dukejones/.cargo/git/checkouts/moq-71b39088639cef96/4a6f522/js/common/vite-plugin-worklet.ts";

const pinJs = "/Users/dukejones/.cargo/git/checkouts/moq-71b39088639cef96/4a6f522/js";

// The watch package is the workspace itself, so a filtered install does not
// publish an @moq/watch entry. Map each @moq import through that package's exports.
function pinPackages(): Plugin {
  return {
    name: "pin-moq-packages",
    enforce: "pre",
    resolveId(id) {
      if (!id.startsWith("@moq/")) return null;
      const [name, ...sub] = id.slice("@moq/".length).split("/");
      const pkg = path.join(pinJs, name);
      const meta = JSON.parse(fs.readFileSync(path.join(pkg, "package.json"), "utf8")) as {
        exports?: Record<string, string | { import?: string; default?: string }>;
      };
      const key = sub.length ? `./${sub.join("/")}` : ".";
      const exp = meta.exports?.[key];
      const file = typeof exp === "string" ? exp : exp?.import || exp?.default;
      if (!file) return null;
      return path.join(pkg, file);
    },
  };
}

// The libav plugin applies to production builds and needs @moq/libav's wasm.
// That package is unpublished at pin 4a6f522 and its build script wants Nix.
// The worklet plugin runs for the dev server, which is what Chromium WebCodecs uses.
export default defineConfig({
  plugins: [pinPackages(), worklet(), libav()],
  server: { host: "127.0.0.1", port: 18125, strictPort: true, fs: { allow: [pinJs, __dirname] } },
});
