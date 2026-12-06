// SPDX-License-Identifier: AGPL-3.0-or-later
// Production build of the protected call page (amendment §4). WebCodecs only:
//  - NO libav() plugin, and BOTH polyfill import edges of hang/src/util/libav.ts (@moq/libav and
//    @kixelated/libavjs-webcodecs-polyfill) resolve to a module that throws a typed audio_api_missing
//    (advise 38840270 A4). The page's capability gate keeps those paths from being constructed.
//  - The pinned worklet plugin emits hosted worklets/workers. Its three generated loaders are then
//    normalized (hosted-loaders.mjs, C3 F4) to parameterless async arrows returning the CONSTANT
//    versioned target, so no runtime base URL object and no `?worklet-blob` fallback edge remains.
//    `?worklet-blob` still resolves to a refusing module as a backstop.
//  - Every emitted file lands under one versioned directory; finalize.mjs replaces the base placeholder
//    with the content-derived build id and writes the closed manifest.
// Inputs come from the VERIFIED pinned tree only (MOQ_PIN_JS, checked by build-page.sh), never a HOME alias.
import fs from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { defineConfig, type Plugin } from "vite";
import { hostedLoaders } from "./hosted-loaders.mjs";

const pinJs = process.env.MOQ_PIN_JS;
if (!pinJs) throw new Error("MOQ_PIN_JS (verified pinned moq js/) is required; run scripts/build-page.sh");
export const BASE_PLACEHOLDER = "/call/assets/__MJOLNIR_BUILD_ID__/";
const NO_LIBAV = "\0mjolnir-call:no-polyfill";
const NO_BLOB = "\0mjolnir-call:no-worklet-blob";

function pinAliases(): Record<string, string> {
  const alias: Record<string, string> = {};
  for (const name of fs.readdirSync(pinJs!)) {
    const metaPath = path.join(pinJs!, name, "package.json");
    if (!fs.existsSync(metaPath)) continue;
    const meta = JSON.parse(fs.readFileSync(metaPath, "utf8")) as { exports?: Record<string, string | { import?: string; default?: string }> };
    for (const [key, exp] of Object.entries(meta.exports ?? {})) {
      const file = typeof exp === "string" ? exp : exp?.import || exp?.default;
      if (!file) continue;
      alias[key === "." ? `@moq/${name}` : `@moq/${name}/${key.slice(2)}`] = path.join(pinJs!, name, file);
    }
  }
  return alias;
}

function boundary(alias: Record<string, string>): Plugin {
  return {
    name: "mjolnir-call-boundary",
    enforce: "pre",
    resolveId(id) {
      if (id === "@moq/libav" || id === "@kixelated/libavjs-webcodecs-polyfill" || id.startsWith("@moq/libav/") || id.startsWith("@kixelated/libavjs-webcodecs-polyfill/")) return NO_LIBAV;
      if (id.endsWith("?worklet-blob")) return NO_BLOB;
      return alias[id] ?? null;
    },
    load(id) {
      if (id === NO_LIBAV) return `const e = new Error("audio_api_missing"); e.code = "audio_api_missing"; throw e;\nexport default undefined;`;
      if (id === NO_BLOB) return `const e = new Error("worklet_blob_refused"); e.code = "worklet_blob_refused"; throw e;\nexport default undefined;`;
      return null;
    },
  };
}

// Record every bundled module id (finalize.mjs checks the graph and derives the package pins/notices).
function moduleList(): Plugin {
  return {
    name: "mjolnir-call-modules",
    apply: "build",
    // "post": Vite emits the single stylesheet (cssCodeSplit: false) in its own generateBundle; this
    // must see the complete output or the graph would omit it.
    generateBundle: { order: "post", handler(_opts, bundle) {
      const ids = new Set<string>();
      for (const out of Object.values(bundle)) if (out.type === "chunk") for (const id of Object.keys(out.modules)) ids.add(id);
      this.emitFile({ type: "asset", fileName: "modules.json", source: JSON.stringify([...ids].sort(), null, 1) });
      // The bundler's own graph (review R5): finalize.mjs proves closure from this, not from text.
      const chunks: Record<string, unknown> = {};
      const assets: string[] = [];
      for (const out of Object.values(bundle)) {
        if (out.type === "asset") {
          if (!["modules.json", "bundle.json", "index.html"].includes(out.fileName)) assets.push(out.fileName); // the shell is checked on its own
          continue;
        }
        const meta = (out as { viteMetadata?: { importedCss?: Set<string>; importedAssets?: Set<string> } }).viteMetadata;
        chunks[out.fileName] = {
          isEntry: out.isEntry,
          imports: [...out.imports].sort(),
          dynamicImports: [...out.dynamicImports].sort(),
          css: [...(meta?.importedCss ?? [])].sort(),
          assets: [...(meta?.importedAssets ?? [])].sort(),
          modules: Object.keys(out.modules).sort(),
        };
      }
      this.emitFile({ type: "asset", fileName: "bundle.json", source: JSON.stringify({ chunks, assets: assets.sort() }, null, 1) });
    } },
  };
}

export default defineConfig(async () => {
  const common = path.join(pinJs, "common");
  const { worklet } = await import(pathToFileURL(path.join(common, "vite-plugin-worklet.ts")).href);
  const alias = pinAliases();
  return {
    root: __dirname,
    base: BASE_PLACEHOLDER,
    logLevel: "info",
    plugins: [boundary(alias), worklet(alias), hostedLoaders({ pinJs, placeholder: BASE_PLACEHOLDER }), moduleList()],
    build: {
      outDir: process.env.CALL_PAGE_OUT ?? path.join(__dirname, "../.page-build"),
      emptyOutDir: true,
      assetsDir: "",
      assetsInlineLimit: 0,
      modulePreload: { polyfill: false },
      sourcemap: false,
      target: "es2022",
      cssCodeSplit: false,
      rollupOptions: {
        input: path.join(__dirname, "index.html"),
        output: { entryFileNames: "[name].js", chunkFileNames: "[name]-[hash].js", assetFileNames: "[name][extname]" },
      },
    },
  };
});
