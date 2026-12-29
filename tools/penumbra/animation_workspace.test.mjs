import test from "node:test";
import assert from "node:assert/strict";
import { makeClip, previewFrame, exportPlan, verifyFrameReceipts, OPUS_DELIVERY_PRESET }
  from "./animation_workspace.mjs";

const snapshot = () => ({ document: "opus-v", generation: 61, revision: "tracks-9", renderRevision: "final-shot-3",
  targets: { camera: ["shot-camera"], light: ["key-area"], occurrence: ["rotor", "race-car"] } });
const settings = { fps: 24, frames: 48, width: 1280, height: 720 };
const authorization = clip => ({ clip: clip.identity, generation: clip.generation,
  profile: "tiled_final", rawExr: true, maxFrames: clip.frames, maxFramePixels: clip.width * clip.height });
const receipt = (plan, index) => ({ index, clip: plan.clip, generation: plan.generation,
  width: plan.width, height: plan.height, format: plan.format, sha256: "ab".repeat(32) });

test("Opus preset uses a half-open second/frame clock and no duplicate loop endpoint", () => {
  const { seconds, fps, width, height } = OPUS_DELIVERY_PRESET;
  const source = snapshot();
  const clip = makeClip(source, { fps, frames: seconds * fps, width, height });
  assert.equal(clip.frames, 1440);
  assert.deepEqual(previewFrame(clip, 0, source).time, [0, 24]);
  assert.deepEqual(previewFrame(clip, 1439, source).time, [1439, 24]);
  for (const index of [-1, 1440, 2.5, "12", NaN]) assert.throws(() => previewFrame(clip, index, source), /frame/);
});
test("scrubbing is deterministic regardless of access order and clones scene identifiers", () => {
  const source = snapshot();
  const clip = makeClip(source, settings);
  const mid = previewFrame(clip, 22, source);
  previewFrame(clip, 47, source);
  previewFrame(clip, 0, source);
  source.targets.occurrence[0] = "not-in-the-clip";
  assert.deepEqual(previewFrame(clip, 22, source), mid);
  assert.deepEqual(mid.targets.occurrence, ["rotor", "race-car"]);
  assert.throws(() => { clip.targets.light.push("other"); }, TypeError);
});
test("scene generation, document and track revision independently invalidate preview and export", () => {
  const source = snapshot();
  const clip = makeClip(source, settings);
  for (const patch of [{ generation: 62 }, { document: "opus-iv" }, { revision: "tracks-10" }, { renderRevision: "changed-light-settings" }]) {
    const changed = { ...source, ...patch };
    assert.throws(() => previewFrame(clip, 0, changed), /snapshot changed/);
    assert.throws(() => exportPlan(clip, changed, { mode: "preview" }), /snapshot changed/);
  }
});
test("explode button accepts a named existing view only, reaches exact open pose, and remembers loop phase", () => {
  const source = snapshot();
  source.targets.explodeView = ["assembly:optics"];
  const open = makeClip(source, { ...settings, explode: "open" });
  assert.equal(previewFrame(open, 0, source).explodeAmount, 0);
  assert.equal(previewFrame(open, 47, source).explodeAmount, 1);
  const loop = makeClip(source, { ...settings, frames: 4, explode: "open-return" });
  assert.deepEqual([0, 1, 2, 3].map(i => previewFrame(loop, i, source).explodeAmount), [0, .5, 1, .5]);
  assert.throws(() => makeClip(source, { ...settings, frames: 3, explode: "open-return" }), /even frame/);
  assert.throws(() => makeClip(source, settings), /one existing exploded view/);
  assert.throws(() => makeClip(snapshot(), { ...settings, explode: "open" }), /one existing exploded view/);
});
test("rejects ambiguous targets, malformed snapshot or out-of-range settings", () => {
  const source = snapshot();
  assert.throws(() => makeClip({ ...source, document: "unsafe/../id" }, settings), /document ID/);
  assert.throws(() => makeClip({ ...source, targets: { camera: ["a", "b"] } }, settings), /exactly one/);
  assert.throws(() => makeClip({ ...source, targets: { ...source.targets, light: ["a", "a"] } }, settings), /Duplicate/);
  assert.throws(() => makeClip({ ...source, generation: undefined }, settings), /generation/);
  assert.throws(() => makeClip(source, { ...settings, fps: 23.976 }), /rate/);
  assert.throws(() => makeClip(source, { ...settings, width: 8192 }), /width/);
  assert.throws(() => makeClip(source, { ...settings, frames: 3601 }), /frame count/);
});
test("sparse target arrays never produce a null target ID", () => {
  for (const kind of ["camera", "light", "occurrence", "explodeView"]) {
    const source = snapshot();
    source.targets[kind] = Array(1);
    assert.throws(() => makeClip(source, settings), new RegExp(`Invalid ${kind} ID`));
  }
});
test("final export refuses capabilities without exact clip and raw budget authorization", () => {
  const source = snapshot();
  const clip = makeClip(source, { ...settings, width: 3840, height: 2160 });
  assert.throws(() => exportPlan(clip, source, { mode: "preview" }), /HD/);
  assert.throws(() => exportPlan(clip, source, { mode: "final" }), /not been qualified/);
  for (const bad of [{ rawExr: false }, { clip: "a different timeline" }, { profile: "preview" },
                     { generation: 0 }, { maxFrames: 47 }, { maxFramePixels: 2073600 }]) {
    assert.throws(() => exportPlan(clip, source, { mode: "final", qualification: { ...authorization(clip), ...bad } }),
                  /not been qualified/);
  }
  assert.equal(exportPlan(clip, source, { mode: "final", qualification: authorization(clip) }).format, "exr");
});
test("one complete EXR sequence is required before encoding; no PNG fallback or partial completion", () => {
  const source = snapshot();
  const clip = makeClip(source, { ...settings, frames: 3 });
  const plan = exportPlan(clip, source, { mode: "final", qualification: authorization(clip) });
  const valid = Array.from({ length: 3 }, (_, i) => receipt(plan, i));
  const observed = valid.map(row => row.sha256);
  assert.equal(verifyFrameReceipts(plan, valid, observed), 3);
  assert.throws(() => verifyFrameReceipts(plan, valid, [observed[0], "aa".repeat(32), observed[2]]), /Frame 1/);
  assert.throws(() => verifyFrameReceipts(plan, valid), /readback hashes/);
  assert.throws(() => verifyFrameReceipts(plan, valid.slice(0, 2), observed), /Missing/);
  for (const patch of [{ index: 0 }, { width: 8 }, { sha256: "ff" }, { format: "png" },
                       { generation: 62 }, { clip: null }]) {
    assert.throws(() => verifyFrameReceipts(plan, [valid[0], { ...valid[1], ...patch }, valid[2]], observed), /Frame 1/);
  }
  assert.equal(exportPlan(clip, source, { mode: "preview" }).format, "png");
});
test("missing animation receipts or readbacks cannot borrow a previous sequence's entries", () => {
  const source = snapshot();
  const clip = makeClip(source, { ...settings, frames: 3 });
  const plan = exportPlan(clip, source, { mode: "final", qualification: authorization(clip) });
  const rows = Array.from({ length: 3 }, (_, i) => receipt(plan, i));
  const hashes = rows.map(row => row.sha256);
  const missingMiddle = values => {
    const partial = values.slice();
    delete partial[1];
    // Keep this fallback local to the test array.
    return Object.setPrototypeOf(partial, values);
  };
  assert.throws(() => verifyFrameReceipts(plan, missingMiddle(rows), hashes), /Frame 1/);
  assert.throws(() => verifyFrameReceipts(plan, rows, missingMiddle(hashes)), /Frame 1/);
  assert.equal(verifyFrameReceipts(plan, rows, hashes), 3);
});
