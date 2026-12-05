// Headless adapter over Session.execute(command, params). Presentation owns
// preview bytes; these command replies carry metadata but not the image itself.
import {nativeId, sameJob} from './workspace_live_contract.mjs';

const requiredJob=job=>{
  if (!nativeId(job)) throw new TypeError('exact native job ID required');
  return structuredClone(job);
};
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
      && reply.resolved?.profile?.mode===mode;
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
    const status=await this.poll(job);
    this.verify(status,mode,generation);
    const f=status.frame;
    if (status.progress?.phase!=='completed' || !masterValid(status.linear_master) ||
        !sameJob(status.job,job) || !sameJob(f?.job,job) || f.scene_generation!==generation || f.executor!=='penumbra')
      throw new Error('no matching retained Final EXR');
    return this.execute('render.export',{job:requiredJob(job),format:'exr',path,overwrite:false});
  }
}
