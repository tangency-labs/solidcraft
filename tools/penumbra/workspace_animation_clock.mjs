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
    document:clip.document,renderRevision:clip.renderRevision,width:clip.width,height:clip.height,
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
  const frames = Array.from({length: end-first}, (_, i) => ({
    index: first+i, time: [first+i, plan.fps], channels: {},
  }));
  for (const [channel,targets] of Object.entries(plan.channels)) {
    const rows = Object.hasOwn(receipts, channel) ? receipts[channel] : [];
    if (!Array.isArray(rows) || rows.length !== (targets.length ? frames.length : 0))
      throw new RangeError(`Incomplete animation channel: ${channel}`);
    for (let i=0;i<frames.length && targets.length;i++) {
      const {index,time,channels} = frames[i];
      // Validate and return the same snapshot. In-process providers can use
      // accessors; checking then cloning would read their value twice.
      const source = Object.hasOwn(rows,i) ? rows[i] : null;
      const row = clonedRecord(source);
      if (!row || row.clip!==plan.clip || row.generation!==plan.generation ||
          row.nativeFrames!==plan.nativeFrames || row.index!==index ||
          !isDeepStrictEqual(row.time,time) ||
          !isDeepStrictEqual(row.targets, targets) || !Object.hasOwn(row,'sample') || row.sample==null)
        throw new RangeError(`Animation channel ${channel} does not match frame ${index}`);
      channels[channel] = row.sample;
    }
  }
  return frames;
}

const record = value => value && Object.getPrototypeOf(value)===Object.prototype;
function clonedRecord(source) {
  if (!record(source)) return null;
  try { return structuredClone(source); }
  catch { return null; }
}
const uint = value => Number.isSafeInteger(value) && value>=0;
const bounded = (x,lo,hi) => Number.isFinite(x) && x>=lo && x<=hi;
const vector = (v,lo,hi) => Array.isArray(v) && v.length===3 &&
  [0,1,2].every(i=>bounded(v[i],lo,hi));
const fixedFields=(item,ignored)=>Object.fromEntries(Object.entries(item).filter(([k])=>!ignored.includes(k)));

function authoredRig(sample,base,revision,targets,bindings) {
  if (!record(sample) || sample.rigRevision!==revision || !record(base) || !record(bindings) ||
      !isDeepStrictEqual(Object.keys(bindings).sort(),[...targets].sort())) return false;
  const slots=new Set();
  for (const id of targets) {
    const binding=bindings[id];
    if (!record(binding) || !['punctual_lights','area_lights'].includes(binding.family) || !uint(binding.slot) ||
        !Array.isArray(base[binding.family]) || binding.slot>=base[binding.family].length) return false;
    const slot=`${binding.family}:${binding.slot}`;
    if (slots.has(slot)) return false;
    slots.add(slot);
  }
  const families=[
    ['punctual_lights',['position_mm','color','intensity'],
      p=>vector(p.position_mm,-1e9,1e9) && vector(p.color,0,1) && bounded(p.intensity,0,64)],
    ['area_lights',['center','radiance'],
      a=>vector(a.center,-1e9,1e9) && vector(a.radiance,0,1e6)],
  ];
  return families.every(([name,dynamic,valid])=>{
    const fixed=base[name]??[], rig=sample[name];
    if (!Array.isArray(fixed) || !Array.isArray(rig) || fixed.length!==rig.length) return false;
    for (let i=0;i<fixed.length;i++) {
      if (!Object.hasOwn(fixed,i) || !Object.hasOwn(rig,i)) return false;
      const source=fixed[i], current=rig[i];
      if (!record(source) || !record(current) || !valid(current)) return false;
      if (!(slots.has(`${name}:${i}`) ? isDeepStrictEqual(fixedFields(source,dynamic),fixedFields(current,dynamic)) :
        isDeepStrictEqual(source,current))) return false;
    }
    return true;
  });
}

function cameraValid(c) {
  return record(c) && vector(c.target,-Infinity,Infinity) &&
    [c.yaw,c.pitch,c.roll,c.distance,c.fov].every(Number.isFinite) &&
    c.distance>0 && c.distance<=1e15 && Math.abs(c.pitch)<=Math.PI/2 &&
    c.fov>=0 && c.fov<3 && ['y','z'].includes(c.up);
}

// Stage request + scene pairs only after the entire native batch is validated.
// Capture handles are host-owned immutable scene bindings, not a render RPC
// field. Dispatch must resolve the handle and compare the resulting generation
// instead of rendering the live editor's in-place scene.
export function assembleNativeFinalBatch(plan, receipts, shot) {
  const snapshot=clonedRecord(shot);
  const settingsForClip=snapshot?.settings;
  if (!snapshot || snapshot.clip!==plan.clip || snapshot.document!==plan.document ||
      snapshot.renderRevision!==plan.renderRevision || snapshot.generation!==plan.generation ||
      !record(settingsForClip) || settingsForClip.mode!=='final' || settingsForClip.format!=='png' ||
      settingsForClip.width!==plan.width || settingsForClip.height!==plan.height ||
      settingsForClip.job?.method!=='gpu_path' || settingsForClip.job.options?.linear_exr!==true)
    throw new RangeError('Final shot does not match the frozen animation clip');
  const frames=checkedFrameJoin(plan,receipts);
  const handles=new Set();
  return frames.map(({index,time,channels:{camera,light,pose}})=>{
    const scene=pose??snapshot.staticScene;
    if (!record(scene) || scene.document!==plan.document || scene.baseGeneration!==plan.generation ||
        typeof scene.handle!=='string' || !scene.handle || !uint(scene.sceneGeneration) ||
        (pose ? (scene.index!==index || handles.has(scene.handle)) : scene.sceneGeneration!==plan.generation))
      throw new RangeError(`Animation frame ${index} has no matching staged CAD capture`);
    if (pose) handles.add(scene.handle);
    if (!cameraValid(camera)) throw new RangeError(`Invalid native animation camera at frame ${index}`);
    const settings=structuredClone(snapshot.settings);
    settings.camera=camera;
    if (light) {
      const lighting=settings.job.options.lighting;
      if (!authoredRig(light,lighting,plan.renderRevision,plan.channels.light,snapshot.lightSlots))
        throw new RangeError(`Animated finite light rig changed topology or revision at frame ${index}`);
      lighting.punctual_lights=light.punctual_lights;
      lighting.area_lights=light.area_lights;
    }
    return {index,time,clip:plan.clip,clipGeneration:plan.generation,scene:structuredClone(scene),
      params:{settings,experimental_executor:'penumbra',replace:false}};
  });
}
