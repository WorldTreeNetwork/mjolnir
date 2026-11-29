import assert from "node:assert/strict";
import test from "node:test";
import { readyPair, stillMoving } from "./gate.mjs";

test("two decoded samples with moving timestamps are ready", () => {
  const first = { videoFrames: 27, painted: 1.0, media: "1" };
  const second = { videoFrames: 74, painted: 2.5, media: "2.5" };
  assert.equal(readyPair(first, second), true);
});

test("a frame count that does not advance is not ready", () => {
  assert.equal(readyPair({ videoFrames: 10, painted: 1 }, { videoFrames: 10, painted: 2 }), false);
});

test("frames without a timestamp change are not ready", () => {
  assert.equal(readyPair({ videoFrames: 10, painted: 1, media: "1" }, { videoFrames: 11, painted: 1, media: "1" }), false);
});

test("post-cap progress is a later decoded frame on the same counter", () => {
  assert.equal(stillMoving({ videoFrames: 74 }, { videoFrames: 90 }), true);
  assert.equal(stillMoving({ videoFrames: 74 }, { videoFrames: 74 }), false);
});
