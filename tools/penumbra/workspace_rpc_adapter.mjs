// Headless adapter over Session.execute(command, params). Presentation owns
// preview bytes; these command replies carry metadata but not the image itself.
export class WorkspaceRpc {
  constructor(execute) {this.execute=execute;}

  async start({mode, generation, settings, samples, maxDepth, denoise=false}) {
    if (!['preview','final'].includes(mode) || !Number.isSafeInteger(generation) || generation<0)
      throw new TypeError('invalid render intent');
    const req={progressive:true,experimental_executor:'penumbra',replace:false,
      samples,max_depth:maxDepth,denoise,linear_exr:mode==='final',
      settings:{...structuredClone(settings),mode}};
    const check=await this.execute('render.preflight',structuredClone(req));
    this.verify(check,mode,generation);
    const started=await this.execute('render.start',structuredClone(req));
    // Preflight and start are separate operations. Any accepted but stale job
    // remains tracked until terminal; never free its slot on cancel request.
    return {start:started,stale:!this.matches(started,mode,generation)};
  }

  matches(reply,mode,generation) {
    return reply?.scene_generation===generation && reply.resolved?.executor==='penumbra'
      && reply.resolved?.profile?.mode===mode;
  }
  verify(reply,mode,generation) {
    if (!this.matches(reply,mode,generation)) throw new Error('stale or incompatible Penumbra preflight');
  }

  async poll(job) {return this.execute('render.status',{job:structuredClone(job)});}
  async cancel(job) {return this.execute('render.cancel',{job:structuredClone(job)});}
  async exportFinal({job,mode,generation},path) {
    if (mode!=='final') throw new Error('preview is not a Final export');
    const status=await this.poll(job);
    this.verify(status,mode,generation);
    const f=status.frame, same=id=>['generation','serial','session'].every(k=>id?.[k]===job[k]);
    if (status.progress?.phase!=='completed' || !status.linear_master ||
        !same(status.job) || !same(f?.job) || f.scene_generation!==generation || f.executor!=='penumbra')
      throw new Error('no matching retained Final EXR');
    return this.execute('render.export',{job:structuredClone(job),format:'exr',path,overwrite:false});
  }
}
