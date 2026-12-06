// Return a digest of a high-entropy synthetic fixture only for this experiment.
import { createHash } from "node:crypto";
const value = process.env.SPIKE_FIXTURE;
const digest = value ? createHash("sha256").update(value).digest("hex") : "absent";
Bun.serve({ port: 3000, fetch() { return new Response(digest); } });
