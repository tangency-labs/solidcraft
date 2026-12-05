// Headless adapter over Session.execute(command, params). Presentation owns
// preview bytes; these command replies carry metadata but not the image itself.
import {nativeId, sameJob} from './workspace_live_contract.mjs';
import {isDeepStrictEqual} from 'node:util';

const requiredJob=job=>{
  if (!nativeId(job)) throw new TypeError('exact native job ID required');
  return structuredClone(job);
};
const sameFrame=(a,b)=>a && b &&
  sameJob(a.job,b.job) && ['scene_generation','backend','executor','width','height',
    'encoding','alpha','png_bytes','png_sha256'].every(k=>a[k]===b[k]);
const masterValid=m=>m?.encoding==='scene_linear_srgb_d65' &&
  m.alpha==='coverage_premultiplied' && Number.isSafeInteger(m.bytes) && m.bytes>0 &&
  typeof m.sha256==='string' && /^[a-f0-9]{64}$/.test(m.sha256);

export class WorkspaceRpc {
  constructor(execute) {this.execute=execute;}

  async start({mode, generation, settings, samples, maxDepth, supersampling=1, denoise=false}) {
    if (!['preview','final'].includes(mode) || !Number.isSafeInteger(generation) || generation<0)
      throw new TypeError('invalid render intent');
    if (!settings || settings.job!=null || settings.width==null || settings.height==null)
      throw new TypeError('transient render settings require explicit dimensions and no saved job');
    if (![1,2].includes(supersampling) || typeof denoise!=='boolean')
      throw new TypeError('supersampling must be 1 or 2 and denoise must be boolean');
    const req={progressive:true,experimental_executor:'penumbra',replace:false,
      samples,max_depth:maxDepth,supersampling,denoise,linear_exr:mode==='final',
      settings:{...structuredClone(settings),mode}};
    const check=await this.execute('render.preflight',structuredClone(req));
    this.verify(check,mode,generation);
    if (!this.matchesQuality(check,req)) throw new Error('Penumbra preflight changed requested quality');
    const started=await this.execute('render.start',structuredClone(req));
    // Preflight and start are separate operations. Any accepted but stale job
    // remains tracked until terminal; never free its slot on cancel request.
    requiredJob(started?.job);
    return {start:started,stale:!this.matches(started,mode,generation) || !this.matchesQuality(started,req)};
  }

  matches(reply,mode,generation) {
    return reply?.scene_generation===generation && reply.resolved?.executor==='penumbra'
      && reply.resolved?.profile?.mode===mode && reply.resolved.profile.operation==='image';
  }
  matchesQuality(reply,req) {
    const o=reply?.options, r=reply?.resolved;
    return !!o && r?.width===req.settings.width && r?.height===req.settings.height &&
      (req.samples===undefined || o.samples===req.samples) &&
      (req.max_depth===undefined || o.max_depth===req.max_depth) &&
      (o.supersampling===undefined ? 1 : o.supersampling)===req.supersampling &&
      o.denoise===req.denoise && o.linear_exr===req.linear_exr;
  }

  verify(reply,mode,generation) {
    if (!this.matches(reply,mode,generation)) throw new Error('stale or incompatible Penumbra preflight');
  }

  async poll(job) {return this.execute('render.status',{job:requiredJob(job)});}
  async cancel(job) {return this.execute('render.cancel',{job:requiredJob(job)});}
  async exportFinal({job,mode,generation},path) {
    if (mode!=='final') throw new Error('preview is not a Final export');
    job=requiredJob(job);
    const status=await this.poll(job);
    this.verify(status,mode,generation);
    const f=status.frame, m=status.linear_master, resolved=status.resolved;
    if (status.progress?.phase!=='completed' || status.options?.linear_exr!==true || !masterValid(m) ||
        !sameJob(status.job,job) || !sameJob(f?.job,job) || f.scene_generation!==generation ||
        f.executor!=='penumbra' || f.backend!==resolved.backend || f.width!==resolved.width ||
        f.height!==resolved.height || ![f.width,f.height,f.png_bytes].every(n=>Number.isSafeInteger(n)&&n>0) ||
        f.encoding!=='srgb' || f.alpha!=='straight' || !/^[a-f0-9]{64}$/.test(f.png_sha256))
      throw new Error('no matching retained Final EXR');
    const expectedFrame=structuredClone(f), expectedMaster=structuredClone(m);
    const written=await this.execute('render.export',{job:requiredJob(job),format:'exr',path,overwrite:false});
    // A native command may already have written the file. An inconsistent
    // acknowledgement is never a success and must not trigger an automatic retry.
    if (!sameJob(written?.job,job) || written.path!==path || written.format!=='exr' ||
        written.bytes!==expectedMaster.bytes || written.encoding!==expectedMaster.encoding || written.alpha!==expectedMaster.alpha ||
        !masterValid(written.linear_master) || written.linear_master.sha256!==expectedMaster.sha256 ||
        written.linear_master.bytes!==expectedMaster.bytes || !sameFrame(written.frame,expectedFrame))
      throw new Error('Final EXR write could not be verified; check the destination before retrying');
    return written;
  }
}

const positive=n=>Number.isSafeInteger(n) && n>0;
const uint=n=>Number.isSafeInteger(n) && n>=0;
const record=o=>o && Object.getPrototypeOf(o)===Object.prototype;
const stages=['request','options','environment','textures'];
const warns=r=>r?.param_warnings!==undefined && (!Array.isArray(r.param_warnings) || r.param_warnings.length>0);

function matchesTypedFinal(reply,settings) {
  const request=reply?.request, got=reply?.options, want=settings.job.options;
  if (!record(request) || !record(got) || warns(reply) ||
      reply.resolved?.width!==settings.width || reply.resolved?.height!==settings.height ||
      reply.resolved?.format!=='png' || request.width!==settings.width || request.height!==settings.height ||
      !isDeepStrictEqual(request.camera,settings.camera) ||
      request.transparent_background!==(settings.job.transparent_background??false) ||
      got.linear_exr!==true) return false;
  for (const k of ['samples','max_depth','seed','denoise','supersampling']) {
    if (want[k]!==undefined && (k==='supersampling' ? got[k]??1 : got[k])!==want[k]) return false;
  }
  if (want.lighting) {
    for (const k of ['punctual_lights','area_lights']) {
      if (!isDeepStrictEqual(got.lighting?.[k]??[],want.lighting[k]??[])) return false;
    }
  }
  if (want.hdr && (reply.environment?.source_sha256!==want.hdr.resource ||
      reply.environment?.rotation_rad!==want.hdr.rotation_rad ||
      reply.environment?.intensity!==want.hdr.intensity)) return false;
  return true;
}

// The native host alone can resolve an immutable staged scene into a fresh
// scratch render owner. Never dispatch this request on the active editor.
export async function startStagedFinal(frame, bindScratch) {
  const {scene,index,clip,clipGeneration,params}=structuredClone(frame??{});
  if (typeof clip!=='string' || !clip || !uint(clipGeneration) || clipGeneration!==scene?.baseGeneration ||
      !uint(index) || !record(scene) || typeof scene.handle!=='string' || !scene.handle ||
      !uint(scene.sceneGeneration) || (scene.index!==undefined && scene.index!==index) ||
      typeof bindScratch!=='function' || !record(params) || Object.keys(params).length!==3 ||
      params.experimental_executor!=='penumbra' || params.replace!==false ||
      !record(params.settings) || params.settings.mode!=='final' || params.settings.format!=='png' ||
      !positive(params.settings.width) || !positive(params.settings.height) ||
      params.settings.job?.method!=='gpu_path' || params.settings.job.options?.linear_exr!==true)
    throw new TypeError('staged Final requires an exact typed request and frame capture');
  const intent=params.settings.job.options;
  if (intent.denoise===true || intent.clamp_indirect!=null)
    throw new Error('staged Penumbra Final cannot preserve native GPU-path-only denoise or clamp_indirect');
  const bound=await bindScratch({index,clip,clipGeneration,scene:structuredClone(scene)});
  if (!bound || bound.index!==index || bound.clip!==clip || bound.clipGeneration!==clipGeneration ||
      !isDeepStrictEqual(bound.scene,scene) ||
      !positive(bound.owner) || typeof bound.captureHandle!=='string' || !bound.captureHandle ||
      typeof bound.execute!=='function')
    throw new Error('Final frame did not bind to its exact scratch capture');
  const {owner,captureHandle}=bound;
  const invoke=bound.execute.bind(bound), generation=scene.sceneGeneration;
  const rpc=new WorkspaceRpc(invoke), mode='final';
  const check=structuredClone(await invoke('render.preflight',structuredClone(params)));
  rpc.verify(check,mode,generation);
  if (!matchesTypedFinal(check,params.settings)) throw new Error('staged Final preflight did not preserve the typed frame');
  const start=structuredClone(await invoke('render.start',structuredClone(params)));
  const job=requiredJob(start?.job);
  const own=job.session===owner;
  const sameCapture=reply=>rpc.matches(reply,mode,generation) && matchesTypedFinal(reply,params.settings) &&
    stages.every(k=>isDeepStrictEqual(check[k]??null,reply[k]??null));
  const stale=!own || !sameCapture(start);
  // Expose an accepted stale job, but do not allow this adapter to control an
  // ID it cannot prove belongs to its exact scratch session.
  return Object.freeze({start,stale,index,clip,clipGeneration,captureHandle,sceneGeneration:generation,
    cancel:own ? ()=>rpc.cancel(job) : null,
    frameBinding:stale ? null : path=>{
      if (typeof path!=='string' || !/\.exr$/i.test(path)) throw new TypeError('exact Final EXR destination required');
      // Bind the manifest before writing, without relabelling a returned job
      // with whichever clip happens to be active by the time it completes.
      return Object.freeze({index,clip,clipGeneration,captureHandle,sceneGeneration:generation,
        path,job:Object.freeze(requiredJob(job))});
    },
    exportFinal:stale ? null : path=>new WorkspaceRpc(async(command,input)=>{
      const reply=await invoke(command,input);
      if (command==='render.status' && !sameCapture(reply))
        throw new Error('staged Final changed before export');
      return reply;
    }).exportFinal({job,mode,generation},path),
  });
}
