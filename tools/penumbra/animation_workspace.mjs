// Opus-first Animation Workspace readiness contract. Not an engine command.
const TOKEN = /^[A-Za-z0-9][A-Za-z0-9._:-]{0,127}$/;
const SHA256 = /^[a-f0-9]{64}$/;
export const OPUS_DELIVERY_PRESET = Object.freeze({ seconds: 60, fps: 24, width: 3840, height: 2160 });
const TARGET_KINDS = Object.freeze(["camera", "light", "occurrence", "explodeView"]);
function fail(message) { throw new RangeError(message); }
function token(x, field) {
  if (typeof x !== "string" || !TOKEN.test(x)) fail(`Invalid ${field} ID`);
  return x;
}
function integer(x, min, max, field) {
  if (!Number.isInteger(x) || x < min || x > max) fail(`Invalid ${field}`);
  return x;
}
function frameRate(x) {
  if (![24, 25, 30].includes(x)) fail("Unsupported preview frame rate");
  return x;
}
function uniqueTargets(values, kind) {
  if (!Array.isArray(values) || values.length > 512) fail(`Invalid ${kind} targets`);
  const result = Array.from({ length: values.length }, (_, i) =>
    token(Object.hasOwn(values, i) ? values[i] : undefined, kind));
  if (new Set(result).size !== result.length) fail(`Duplicate ${kind} ID`);
  return Object.freeze(result);
}

// The document is never modified. The supplied track revision represents
// an immutable snapshot of keys/poses, not a pointer to live workspace state.
export function makeClip(snapshot, settings) {
  if (!snapshot || !settings) fail("Missing animation snapshot or settings");
  const document = token(snapshot.document, "document");
  const generation = integer(snapshot.generation, 0, Number.MAX_SAFE_INTEGER, "scene generation");
  const revision = token(snapshot.revision, "track revision");
  const renderRevision = token(snapshot.renderRevision, "render settings revision");
  const fps = frameRate(settings.fps);
  const frames = integer(settings.frames, 2, 3600, "frame count");
  const width = integer(settings.width, 16, 7680, "width");
  const height = integer(settings.height, 16, 4320, "height");
  if (width * height > 7680 * 4320) fail("Frame pixel budget exceeded");
  const explode = settings.explode ?? "none";
  if (!["none", "open", "open-return"].includes(explode)) fail("Invalid exploded-view action");
  const targets = {};
  for (const kind of TARGET_KINDS) targets[kind] = uniqueTargets(snapshot.targets?.[kind] ?? [], kind);
  if (targets.camera.length !== 1) fail("Choose exactly one active shot camera");
  if ((explode === "none" && targets.explodeView.length !== 0) ||
      (explode !== "none" && targets.explodeView.length !== 1))
    fail("Choose one existing exploded view only when the explosion is enabled");
  // A mirrored animation must have a representable fully open key.
  if (explode === "open-return" && (frames % 2 !== 0 || frames < 4))
    fail("Explode and return needs an even frame count of at least four");
  const identity = JSON.stringify([document, generation, revision, renderRevision, fps, frames, width, height,
                                   explode, TARGET_KINDS.map(k => targets[k])]);
  return Object.freeze({ document, generation, revision, renderRevision, fps, frames, width, height,
                         explode, targets: Object.freeze(targets), identity });
}

export function previewFrame(clip, frame, current) {
  integer(frame, 0, clip.frames - 1, "frame");
  if (current?.document !== clip.document || current?.generation !== clip.generation ||
      current?.revision !== clip.revision || current?.renderRevision !== clip.renderRevision) fail("Animation snapshot changed; rebind before rendering");
  // For a sequence of N frames the half-open time range is [0, N/fps).
  // An open-only last stored frame reaches full separation. In open-return,
  // frame N/2 is fully open; implicit frame N is the exact assembled state.
  // Never emit both start and end frames of a loop.
  const half = clip.frames / 2;
  const amount = clip.explode === "open" ? frame / (clip.frames - 1) :
    clip.explode === "open-return" ? Math.min(frame, clip.frames - frame) / half : null;
  return Object.freeze({
    clip: clip.identity, index: frame, time: Object.freeze([frame, clip.fps]),
    generation: clip.generation, targets: clip.targets, explodeAmount: amount,
  });
}

export function exportPlan(clip, current, options) {
  previewFrame(clip, 0, current);
  if (options?.mode === "preview") {
    if (clip.width * clip.height > 1920 * 1080) fail("Draft export is capped at HD");
    return Object.freeze({ mode: "preview", clip: clip.identity, generation: clip.generation,
                           frames: clip.frames, width: clip.width, height: clip.height, format: "png" });
  }
  if (options?.mode !== "final") fail("Choose draft or final explicitly");
  // The host provides an immutable, scoped qualification seam after actual
  // successful preflight. A generic GPU capability bit is not sufficient.
  const grant = options.qualification;
  if (!grant || grant.clip !== clip.identity || grant.generation !== clip.generation ||
      grant.profile !== "tiled_final" || grant.rawExr !== true ||
      !Number.isSafeInteger(grant.maxFrames) || grant.maxFrames < clip.frames ||
      !Number.isSafeInteger(grant.maxFramePixels) || grant.maxFramePixels < clip.width * clip.height)
    fail("Final sequence has not been qualified for this clip");
  return Object.freeze({ mode: "final", clip: clip.identity, generation: clip.generation,
                         frames: clip.frames, width: clip.width, height: clip.height, format: "exr" });
}

// Check frame identity and fresh file digests before encoding. The adapter
// must read/hash staged files independently of receipt storage. This pure
// gate accepts the observed digests separately from submitted frame metadata.
export function verifyFrameReceipts(plan, receipts, observedDigests) {
  if (!Array.isArray(receipts) || receipts.length !== plan.frames ||
      !Array.isArray(observedDigests) || observedDigests.length !== plan.frames)
    fail("Missing or duplicate frames or missing readback hashes");
  for (let i = 0; i < plan.frames; i++) {
    if (!Object.hasOwn(receipts, i) || !Object.hasOwn(observedDigests, i))
      fail(`Frame ${i} is missing its receipt or readback hash`);
    const row = receipts[i];
    if (!row || row.index !== i || row.clip !== plan.clip || row.generation !== plan.generation ||
        row.width !== plan.width || row.height !== plan.height || row.format !== plan.format ||
        typeof row.sha256 !== "string" || !SHA256.test(row.sha256) || observedDigests[i] !== row.sha256)
      fail(`Frame ${i} does not match the frozen sequence`);
  }
  return plan.frames;
}
