import { test } from "node:test";
import assert from "node:assert/strict";
import { retiredAfter } from "./events.mjs";

test("retire requires a new end for the active epoch, not reconnect history", () => {
  const events = [{ kind: "instance_ended", epoch: "current" }, { kind: "accepted", epoch: "current" }];
  const offset = events.length;
  assert.equal(retiredAfter(events, offset, "current"), false);
  events.push({ kind: "instance_ended", epoch: "old" });
  assert.equal(retiredAfter(events, offset, "current"), false);
  events.push({ kind: "instance_ended", epoch: "current" });
  assert.equal(retiredAfter(events, offset, "current"), true);
});
