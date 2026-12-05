// Plan a one-shot launch. A saved shot and a transient draft are disjoint
// request forms, and neither grants permission to mutate a saved project.
import {isDeepStrictEqual} from 'node:util';

const clone=v=>structuredClone(v);
const cleanRecord=v=>v && Object.getPrototypeOf(v)===Object.prototype;
const inRange=(v,lo,hi)=>Number.isInteger(v) && v>=lo && v<=hi;

export function planPenumbraPreset({saved,draft,preset,manual=null}) {
  const scope={samples:[1,65536],max_depth:[1,64],supersampling:[1,2]};
  if(manual!==null && (!cleanRecord(manual) || Object.entries(manual).some(([k,v])=>
    !Object.hasOwn(scope,k) || !inRange(v,...scope[k]))))
    throw new TypeError('invalid advanced quality override');
  if(saved?.cleanPersisted===true && saved?.dirty===false && saved?.method==='gpu_path') {
    if(typeof saved.name!=='string' || !saved.name.trim()) throw new TypeError('saved shot must have an exact name');
    if(manual===null)
      return {source:'saved',params:{setup:saved.name,experimental_executor:'penumbra'}};
    // Keep authored options in the native typed form, never re-create them
    // from runtime fields that do not represent all persisted features.
    const wire=saved.settings;
    if(!cleanRecord(wire) || wire.name!==saved.name || !cleanRecord(wire.setup) ||
      !cleanRecord(wire.setup.job) || wire.setup.job.method!=='gpu_path' ||
      !cleanRecord(wire.setup.job.options) ||
      (wire.param_warnings!==undefined && (!Array.isArray(wire.param_warnings) || wire.param_warnings.length)))
      throw new TypeError('advanced saved shot requires exact named setup snapshot');
    const settings=clone(wire.setup);
    Object.assign(settings.job.options,manual);
    return {source:'saved_override',params:{settings,experimental_executor:'penumbra',replace:false}};
  }
  if(!cleanRecord(draft) || !cleanRecord(preset) || !cleanRecord(draft.settings))
    throw new TypeError('transient launch requires a draft and resolved preset');
  if(Object.keys(preset).some(k=>!Object.hasOwn(scope,k)))
    throw new TypeError('quality preset cannot modify the scene');
  const quality={supersampling:1,...preset,...manual};
  for(const [k,range] of Object.entries(scope)) {
    if(!inRange(quality[k],...range)) throw new TypeError('invalid resolved quality: '+k);
  }
  const params=clone(draft);
  // A transient request uses live camera/bindings from the cloned draft,
  // not serialized RenderJob options embedded in that draft.
  const embedded=params.settings.job;
  if (embedded!=null) {
    if (!cleanRecord(embedded) || embedded.method!=='gpu_path' ||
        (embedded.options!==undefined && !cleanRecord(embedded.options)))
      throw new TypeError('cannot detach an unverified saved job');
    // Only the three explicit quality controls may change. The caller must
    // carry every other authored option into the same runtime request. An
    // unsupported field preserved this way then reaches real RPC preflight.
    if(Object.hasOwn(embedded,'transparent_background')) {
      const expected=embedded.transparent_background;
      if(typeof expected!=='boolean' ||
        (Object.hasOwn(params,'transparent_background') && params.transparent_background!==expected))
        throw new TypeError('detached draft changes saved transparency');
      params.transparent_background=expected;
    }
    for(const [key,value] of Object.entries(embedded.options??{})) {
      if(Object.hasOwn(scope,key)) continue;
      if(key==='hdr') throw new TypeError('detached draft cannot carry a saved HDR resource; use the typed saved override');
      const carried=key==='linear_exr' ? true : params[key];
      if(!isDeepStrictEqual(carried,value))
        throw new TypeError('detached draft changes saved option: '+key);
    }
  }
  delete params.settings.job;
  delete params.setup;
  return {source:'draft',params:{...params,...quality,progressive:true,
    replace:false,experimental_executor:'penumbra',linear_exr:true}};
}
