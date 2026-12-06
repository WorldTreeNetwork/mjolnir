// The ONLY final I2 RESULT (mjolnir-rurh.9.10 R2), run by i2-cross.sh AFTER the owned cross exited.
// Usage: node final-result.mjs <privdir> <runId> <crossExit>
import fs from "node:fs";
import { finalI2Result } from "./events.mjs";
const [dir, runId, crossExit] = process.argv.slice(2);
const read = (name) => {
  const f = `${dir}/${name}`;
  if (!fs.existsSync(f)) return undefined;
  try {
    return JSON.parse(fs.readFileSync(f, "utf8"));
  } catch (e) {
    return { unparsable: String(e) };
  }
};
const publisher = read("publisher.json");
const observation = read("driver-observation.json");
const native = read("native-read-browser.json");
const v = finalI2Result({ runId, crossExit: Number(crossExit), publisher, observation, native });
const opaque = (p) => (typeof p === "string" ? p.replace(/[A-Za-z0-9_-]{22}/, "<opaque>") : p);
console.log(
  "RESULT " +
    JSON.stringify({
      mode: "i2native-final",
      runId,
      crossExit: Number(crossExit),
      publication: observation?.publication ? { path: opaque(observation.publication.path), epoch: observation.publication.epoch } : null,
      publisher: publisher ? { ok: publisher.ok, final: publisher.final, failures: publisher.failures, readerFailures: publisher.readerFailures } : null,
      native: native ? { decodedFrames: native.decodedFrames, codecs: native.codecs, codecError: native.codecError, error: native.error, readerTaskFailures: native.readerTaskFailures } : null,
      ok: v.ok,
      reasons: v.reasons,
      codecs: v.codecs,
    }),
);
process.exit(v.ok ? 0 : 1);
