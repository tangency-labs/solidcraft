// Plan a one-shot launch. A saved shot and a transient draft are disjoint
// request forms, and neither grants permission to mutate a saved project.
import {isDeepStrictEqual} from 'node:util';

const clone=v=>structuredClone(v);
const cleanRecord=v=>v && Object.getPrototypeOf(v)===Object.prototype;
const inRange=(v,lo,hi)=>Number.isInteger(v) && v>=lo && v<=hi;

export function planPenumbraPreset({saved,draft,preset,manual=null}) {
  if(manual===null && saved?.cleanPersisted===true && saved?.dirty===false && saved?.method==='gpu_path') {
    if(typeof saved.name!=='string' || !saved.name.trim()) throw new TypeError('saved shot must have an exact name');
    return {source:'saved',params:{setup:saved.name,experimental_executor:'penumbra'}};
  }
  if(!cleanRecord(draft) || !cleanRecord(preset) || !cleanRecord(draft.settings))
    throw new TypeError('transient launch requires a draft and resolved preset');
  const scope={samples:[1,65536],max_depth:[1,64],supersampling:[1,2]};
  if(manual!==null && (!cleanRecord(manual) || Object.entries(manual).some(([k,v])=>
    !Object.hasOwn(scope,k) || !inRange(v,...scope[k]))))
    throw new TypeError('invalid advanced quality override');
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
    for(const [key,value] of Object.entries(embedded.options??{})) {
      if(Object.hasOwn(scope,key)) continue;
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
