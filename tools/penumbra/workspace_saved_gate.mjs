// Named saved GPU shots own all rendering options. Compare two real preflight
// contracts without editing the saved setup or submitting a job.
import {isDeepStrictEqual} from 'node:util';

const CONTEXT_FIELDS = ['request', 'options', 'textures', 'environment', 'stage_panels',
  'transparency', 'refraction', 'coats', 'denoising', 'indirect_clamp'];
const record = value => value !== null && typeof value === 'object' &&
  Object.getPrototypeOf(value) === Object.prototype;
const uint = value => Number.isSafeInteger(value) && value >= 0;
const dimension = value => uint(value) && value > 0;
const optionalRecord = value => value === undefined || record(value);
const nullableRecord = value => value === null || record(value);
const strings = values => Array.isArray(values) && values.every(value => typeof value === 'string');

// Checked/GpuChecked has no job/frame/progress. An archived status or a
// partially cached receipt is not a substitute for the native preflight.
function formatOK(reply, executor, generation) {
  if (!record(reply) || reply.scene_generation !== generation ||
      ['job', 'frame', 'progress'].some(k => Object.hasOwn(reply, k))) return false;
  const {request, options, resolved, admission} = reply;
  return record(resolved) && resolved.executor === executor && record(resolved.profile) &&
    resolved.profile.operation === 'image' && typeof resolved.profile.mode === 'string' &&
    resolved.format === 'png' && dimension(resolved.width) && dimension(resolved.height) &&
    record(admission) && record(request) && record(request.camera) &&
    request.width === resolved.width && request.height === resolved.height &&
    ['native_worker','cooperative'].includes(reply.host) &&
    uint(reply.stage_panels) && nullableRecord(reply.environment) && nullableRecord(reply.textures) &&
    ['opaque_only','coverage_alpha','physical_transmission'].includes(reply.transparency) &&
    typeof reply.refraction === 'boolean' &&
    reply.refraction === (reply.transparency === 'physical_transmission') &&
    strings(reply.dielectric_boundaries) && optionalRecord(reply.denoising) &&
    optionalRecord(reply.indirect_clamp) &&
    (reply.coats === undefined || (Array.isArray(reply.coats) && reply.coats.every(record))) &&
    (reply.param_warnings === undefined || strings(reply.param_warnings)) &&
    record(options) && dimension(options.samples) && dimension(options.max_depth);
}

export async function savedPenumbraGate(execute, {setup, generation}) {
  if (typeof setup !== 'string' || !setup.trim() || !uint(generation))
    throw new TypeError('exact saved setup and scene generation required');
  const status = (state, extra={}) => ({state, setup, generation, ...extra});
  // No settings, no top-level quality overrides, no render.start or mutation.
  let legacy, candidate;
  try { legacy = structuredClone(await execute('render.preflight', {setup})); }
  catch (e) { return status('legacy_refused', {reason:String(e)}); }
  if (!formatOK(legacy, 'gpu-path', generation) || legacy.param_warnings?.length)
    return status('legacy_not_comparable');
  try { candidate = structuredClone(await execute('render.preflight', {setup, experimental_executor:'penumbra'})); }
  catch (e) { return status('penumbra_refused', {reason:String(e)}); }
  if (!formatOK(candidate, 'penumbra', generation) || candidate.param_warnings?.length)
    return status('penumbra_not_comparable');

  const changed = CONTEXT_FIELDS.filter(k => !isDeepStrictEqual(legacy[k], candidate[k]));
  // The field reports executor capabilities, not the actual scene's shells.
  // Ignore different advertised support for opaque shots, but never let it
  // substitute for a complete migration test on a shot containing glass.
  if ((legacy.refraction || candidate.refraction) &&
      !isDeepStrictEqual(new Set(legacy.dielectric_boundaries), new Set(candidate.dielectric_boundaries)))
    changed.push('dielectric_boundaries');
  for (const key of ['width','height','format']) {
    if (legacy.resolved[key] !== candidate.resolved[key]) changed.push('resolved.'+key);
  }
  if (legacy.resolved.profile.mode !== candidate.resolved.profile.mode) changed.push('resolved.profile.mode');
  if (changed.length) return status('capture_differs', {changed});
  return status('request_compatible'); // Not evidence of visual parity or permission to migrate.
}
