// Served from a staged directory (run-vectors.sh): js/e2ee/src (pinned), drafts/ (exact JSON),
// node_modules -> the pinned install. `bun:test` resolves to the local shim.
import { fileURLToPath } from "node:url";
export default {
  root: process.cwd(),
  resolve: { alias: { "bun:test": fileURLToPath(new URL("./bun-test-shim.ts", import.meta.url)) } },
  server: { host: "127.0.0.1", strictPort: true, fs: { strict: false } },
  logLevel: "warn",
};
