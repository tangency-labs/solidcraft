// Named saved GPU shots own all rendering options. Compare two real preflight
// contracts without editing the saved setup or submitting a job.
import {isDeepStrictEqual} from 'node:util';

const CONTEXT_FIELDS=['request','options','textures','environment','stage_panels',
  'transparency','refraction','dielectric_boundaries'];
const formatOK = (reply,executor,generation) => reply?.scene_generation===generation &&
  reply.resolved?.executor===executor && reply.resolved?.profile?.operation==='image' &&
  reply.resolved.format==='png' && !!reply.request && !!reply.options;

export async function savedPenumbraGate(execute, {setup, generation}) {
  if(typeof setup!=='string' || !setup.trim() || !Number.isSafeInteger(generation) || generation<0)
    throw new TypeError('exact saved setup and scene generation required');
  const status=(state,extra={})=>({state,setup,generation,...extra});
  // No settings, no top-level quality overrides, no render.start or mutation.
  let legacy, candidate;
  try {legacy=await execute('render.preflight',{setup});}
  catch (e) {return status('legacy_refused',{reason:String(e)});}
  if(!formatOK(legacy,'gpu-path',generation)) return status('legacy_not_comparable');
  try {candidate=await execute('render.preflight',{setup,experimental_executor:'penumbra'});}
  catch (e) {return status('penumbra_refused',{reason:String(e)});}
  if(!formatOK(candidate,'penumbra',generation)) return status('penumbra_not_comparable');

  const changed=CONTEXT_FIELDS.filter(k=>!isDeepStrictEqual(legacy[k],candidate[k]));
  for(const key of ['width','height','format']) {
    if(legacy.resolved[key]!==candidate.resolved[key]) changed.push('resolved.'+key);
  }
  if(legacy.resolved.profile.mode!==candidate.resolved.profile.mode) changed.push('resolved.profile.mode');
  if(changed.length) return status('capture_differs',{changed});
  return status('request_compatible'); // Not evidence of visual parity or permission to migrate.
}
