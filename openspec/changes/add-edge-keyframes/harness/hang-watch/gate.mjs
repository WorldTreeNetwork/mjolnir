// Two decoded samples from the pinned Hang watch. No network.

export function stamp(sample) {
  if (sample?.painted != null && sample.painted !== "") return String(sample.painted);
  if (sample?.media) return String(sample.media);
  return null;
}

export function readyPair(first, second) {
  const before = Number(first?.videoFrames);
  const after = Number(second?.videoFrames);
  if (!Number.isFinite(before) || !Number.isFinite(after) || !(after > before)) return false;
  const a = stamp(first);
  const b = stamp(second);
  return a != null && b != null && a !== b;
}

export function stillMoving(mark, later) {
  const before = Number(mark?.videoFrames);
  const after = Number(later?.videoFrames);
  return Number.isFinite(before) && Number.isFinite(after) && after > before;
}
