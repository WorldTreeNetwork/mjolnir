// SPDX-License-Identifier: AGPL-3.0-or-later
// Hosted-loader normalization (C3 F4; proposal-2026-12-06-f4-hosted-loader-normalization.md, accepted
// a4f4c539 for amendment b45f5ce2).
//
// The pinned moq `common/vite-plugin-worklet.ts` turns each `./X.ts?worklet` import into a four-line
// virtual module whose default export builds `new URL("<name>.js", base).href` from a runtime base
// (a shared, mutable URL object) or falls back to a blob import. For the three loaders the call page
// uses, this post transform replaces that exact generated text with a parameterless async arrow
// returning the CONSTANT versioned target "<BASE_PLACEHOLDER><name>.js", which finalize.mjs
// substitutes with the build id. No base object participates in any of the three loads.
//
// Guards (all fatal; nothing is canonicalized or widened):
//   * only the three absolute ids under the verified pin are normalized; any other module id that
//     carries a `?worklet` query (an unknown loader or an unknown variant) is an error;
//   * the incoming code must be EXACTLY the pinned plugin's template for that id, allowing only the
//     single trailing newline the pipeline appends after load(); any other byte is drift;
//   * all three must be seen in every build (state reset in buildStart); buildEnd does not replace
//     an earlier build error with its own.
// The pinned plugin's asset emission (assets/<name>.js) is untouched; this rewrites only the
// generated loader text, never moq or application source.

export const HOSTED_LOADERS = Object.freeze({
  "publish/src/video/capture-worker.ts": "capture-worker.js",
  "publish/src/audio/capture-worklet.ts": "capture-worklet.js",
  "watch/src/audio/render-worklet.ts": "render-worklet.js",
});

/** The pinned plugin's exact generated module for `<path>?worklet` (vite-plugin-worklet.ts load()). */
export function pinnedTemplate(name, path) {
  return [
    `export default async (base) => {`,
    `\tif (base) return new URL(${JSON.stringify(name)}, base).href;`,
    `\treturn (await import(${JSON.stringify(path + "?worklet-blob")})).default;`,
    `};`,
  ].join("\n");
}

/** The normalized module: a parameterless async arrow returning the constant versioned target. */
export const normalizedModule = (placeholder, name) => `export default async () => ${JSON.stringify(placeholder + name)};\n`;

/**
 * @param {{pinJs: string, placeholder: string}} o
 * @returns {import("vite").Plugin}
 */
export function hostedLoaders({ pinJs, placeholder }) {
  if (!pinJs || !placeholder) throw new Error("hostedLoaders: pinJs and placeholder are required");
  const ids = new Map(Object.entries(HOSTED_LOADERS).map(([rel, name]) => [`${pinJs}/${rel}?worklet`, { rel, name, path: `${pinJs}/${rel}` }]));
  let seen = new Set();
  return {
    name: "mjolnir-call-hosted-loaders",
    apply: "build",
    enforce: "post",
    buildStart() {
      seen = new Set();
    },
    transform(code, id) {
      if (!id.includes("?worklet")) return null;
      const entry = ids.get(id);
      if (!entry) throw new Error(`hosted loader not pinned (unknown ?worklet module): ${id}`);
      const want = pinnedTemplate(entry.name, entry.path);
      if (code !== want && code !== want + "\n") throw new Error(`pinned worklet plugin output drifted for ${entry.rel}`);
      if (seen.has(id)) throw new Error(`hosted loader transformed twice in one build: ${entry.rel}`);
      seen.add(id);
      return { code: normalizedModule(placeholder, entry.name), map: null };
    },
    buildEnd(error) {
      if (error) return; // keep the original failure visible
      const missing = [...ids.values()].filter((e) => !seen.has(`${e.path}?worklet`)).map((e) => e.rel);
      if (missing.length) throw new Error(`hosted loaders not normalized: ${missing.join(", ")}`);
    },
  };
}
