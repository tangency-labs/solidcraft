// Headless adapter over Session.execute(command, params). Presentation owns
// preview bytes; these command replies carry metadata but not the image itself.
import {nativeId, sameJob} from './workspace_live_contract.mjs';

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
