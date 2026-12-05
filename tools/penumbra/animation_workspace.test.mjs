import test from "node:test";
import assert from "node:assert/strict";
import { makeClip, previewFrame, exportPlan, verifyFrameReceipts, verifyNativeAnimationFinal, OPUS_DELIVERY_PRESET }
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
test("animation target lists reject holes and inherited entries in every track kind", () => {
  for (const kind of ["camera", "light", "occurrence", "explodeView"]) {
    const source = snapshot();
    const settingsForKind = kind === "explodeView" ? { ...settings, explode: "open" } : settings;
    const inherited = Array(1);
    Object.setPrototypeOf(inherited, Object.assign(Object.create(Array.prototype), { 0: "inherited-id" }));
    for (const targets of [Array(1), [, "target"], inherited]) {
      source.targets[kind] = targets;
      assert.throws(() => makeClip(source, settingsForKind), /Invalid .* targets/);
    }
    source.targets[kind] = Object.freeze(["explicit-id"]);
    assert.deepEqual(makeClip(source, settingsForKind).targets[kind], ["explicit-id"]);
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

test("native Final encoding requires independent file evidence and unique jobs for exact clip frames",()=>{
  const source=snapshot(), clip=makeClip(source,{...settings,frames:3});
  const p=exportPlan(clip,source,{mode:"final",qualification:authorization(clip)});
  const expected=Array.from({length:p.frames},(_,index)=>({index,clip:p.clip,clipGeneration:p.generation,
    // The native exploded-pose probe observed one revision across differing geometry.
    // Per-frame scratch job owners and capture handles, not the revision, distinguish it.
    sceneGeneration:200,captureHandle:`pose-capture-${index}`,job:{session:4+index,serial:1,generation:0},path:`frame-${index}.exr`}));
  const writes=expected.map(e=>({job:{...e.job},path:e.path,format:"exr",bytes:100,
    encoding:"scene_linear_srgb_d65",alpha:"coverage_premultiplied",
    frame:{job:{...e.job},scene_generation:e.sceneGeneration,width:p.width,height:p.height,executor:"penumbra"},
    linear_master:{bytes:100,encoding:"scene_linear_srgb_d65",alpha:"coverage_premultiplied",sha256:"ab".repeat(32)}
  }));
  const files=writes.map(w=>({path:w.path,bytes:w.bytes,sha256:w.linear_master.sha256}));
  // A static scene may produce equal files. The distinct submissions/destinations are what matter.
  assert.equal(verifyNativeAnimationFinal(p,expected,writes,files),3);
  assert.throws(()=>verifyNativeAnimationFinal({...p,mode:"preview"},expected,writes,files),/complete EXR/);
  assert.throws(()=>verifyNativeAnimationFinal(p,expected,writes,files.slice(1)),/complete EXR/);
  for (const corrupt of [
    (e,w)=>{w[1]=w[0];},
    (e,w)=>{w[1].frame.scene_generation=e[1].clipGeneration;},
    (e,w)=>{w[1].frame.executor="gpu-path";},
    (e,w)=>{w[1].frame.height--;},
    (e,w)=>{w[1].alpha="straight";},
    (e,w,f)=>{f[1].sha256="cd".repeat(32);},
    (e,w,f)=>{f[1].bytes--;},
    (e,w,f)=>{f[1].path="other.exr";},
    (e)=>{e[1].clipGeneration++;},
    (e,w)=>{ e[1].job=e[0].job; w[1].job=e[0].job; w[1].frame.job=e[0].job; },
    (e,w)=>{ e[1].job={...e[0].job,serial:2}; w[1].job=e[1].job; w[1].frame.job=e[1].job; },
    (e)=>{ e[1].captureHandle=e[0].captureHandle; },
    (e)=>{ delete e[1].captureHandle; },
    (e,w,f)=>{ e[1].path=e[0].path; w[1].path=e[0].path; f[1].path=e[0].path; },
  ]) {
    const args=structuredClone([expected,writes,files]);
    corrupt(...args);
    assert.throws(()=>verifyNativeAnimationFinal(p,...args),/Native Final frame 1/);
  }
});
