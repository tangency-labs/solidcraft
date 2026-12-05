// Adapter contract for the native SolidCraft pose, camera and light samplers.
// This headless module does not dispatch the solver, evaluate animated light
// values, edit a project or submit a render.
import {previewFrame} from './animation_workspace.mjs';
import {isDeepStrictEqual} from 'node:util';

export function nativeFrameBatch(clip, current, first=0, end=clip.frames) {
  // The native evaluators use u = index/(frames - 1). An open-only explosion
  // needs the final stored frame at u=1; looping clips omit the duplicate seam.
  if (end <= first) throw new RangeError('Animation batch must not be empty');
  const start = previewFrame(clip, first, current);
  previewFrame(clip, end - 1, current);
  // The native CAD evaluator takes exactly one selector. Do not label an
  // exploded pose as also containing independent occurrence motion.
  if (clip.targets.explodeView.length && clip.targets.occurrence.length)
    throw new RangeError('Native pose sampling requires one pose selector and cannot combine an exploded view with independent occurrence motion');
  const nativeFrames = clip.frames + (clip.explode === 'open' ? 0 : 1);
  const channels = {
    camera: clip.targets.camera,
    light: clip.targets.light,
    pose: [...clip.targets.occurrence, ...clip.targets.explodeView],
  };
  return Object.freeze({
    clip: clip.identity,
    generation: start.generation,
    fps: clip.fps,
    nativeFrames,
    output: Object.freeze([first,end]),
    channels: Object.freeze(Object.fromEntries(
      Object.entries(channels).map(([k,v])=>[k,Object.freeze([...v])]))),
  });
}

export function checkedFrameJoin(plan, receipts) {
  if (!receipts || Object.getPrototypeOf(receipts)!==Object.prototype ||
      Object.keys(receipts).some(k=>!Object.hasOwn(plan.channels,k)))
    throw new RangeError('Unexpected animation channel');
  const [first,end] = plan.output;
  const channels = Object.entries(plan.channels).filter(([,targets])=>targets.length);
  for (const [channel,targets] of Object.entries(plan.channels)) {
    const rows = receipts[channel] ?? [];
    if (!Array.isArray(rows) || rows.length !== (targets.length ? end-first : 0))
      throw new RangeError(`Incomplete animation channel: ${channel}`);
    for (let i=0;i<rows.length;i++) {
      const row = rows[i], index = first+i;
      if (!row || row.clip!==plan.clip || row.generation!==plan.generation ||
          row.nativeFrames!==plan.nativeFrames || row.index!==index ||
          !isDeepStrictEqual(row.time,[index,plan.fps]) ||
          !isDeepStrictEqual(row.targets, targets) || !Object.hasOwn(row,'sample') || row.sample==null)
        throw new RangeError(`Animation channel ${channel} does not match frame ${index}`);
    }
  }
  // Release no partially checked frame. Copy nested records so a later
  // provider update cannot overwrite a checked frame during preflight.
  return Array.from({length:end-first},(_,i)=>({
    index:first+i, time:[first+i,plan.fps],
    channels:Object.fromEntries(channels.map(([k])=>[k, structuredClone(receipts[k][i].sample)])),
  }));
}
