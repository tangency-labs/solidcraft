import {nativeId,sameJob} from './workspace_live_contract.mjs';

// Penumbra standard native host only: sparse_preview_passes in wavefront/mod.rs.
// "complete" means completed Quick picture, not an exportable Final request.
export function penumbraCheckpoint(status,{job,generation,width,height,samples},previous) {
  const block=(reason)=>({kind:'reject',reason});
  const positive=v=>Number.isSafeInteger(v) && v>0;
  if (!Number.isSafeInteger(generation) || generation<0 || !positive(width) || !positive(height) ||
      !nativeId(job) || !sameJob(status?.job,job) || status.scene_generation!==generation ||
      status.resolved?.executor!=='penumbra' || status.resolved.profile?.mode!=='preview' ||
      status.resolved.profile.operation!=='image' || status.resolved.format!=='png' ||
      status.resolved.width!==width || status.resolved.height!==height ||
      status.request?.width!==width || status.request.height!==height || status.options?.samples!==samples ||
      !positive(samples)) return block('identity');
  const capture=Object.freeze({job:Object.freeze({...job}),generation,width,height,samples});
  const prior=previous?.capture;
  const sameCapture=prior && sameJob(prior.job,job) && prior.generation===generation &&
    prior.width===width && prior.height===height && prior.samples===samples;
  const phase=status.progress?.phase;
  if (status.error || ['failed','cancelling','cancelled'].includes(phase))
    return block('stopped');
  const validFrame=(f)=>sameJob(f?.job,job) && f.scene_generation===generation &&
    f.executor==='penumbra' && f.backend===status.resolved.backend &&
    typeof f.backend==='string' && f.width===width && f.height===height;
  if (phase==='completed') {
    if (!validFrame(status.frame)) return block('completed_frame');
    return sameCapture && previous.kind==='complete' ? {kind:'hold'} : {kind:'complete',samples,capture};
  }
  if (!['queued','preparing','running','encoding'].includes(phase)) return block('phase');
  if (status.frame) return block('premature_completed_frame');
  if (!status.preview) return {kind:'hold'};
  if (!['running','encoding'].includes(phase)) return block('phase');
  const p=status.preview;
  const passes=samples>12?[3,12]:samples>3?[3]:[];
  if (!Number.isInteger(p.frame_sequence) || p.frame_sequence < 1 ||
      p.samples_per_pixel!==passes[p.frame_sequence-1] || !passes[p.frame_sequence-1] || !validFrame(p.frame))
    return block('checkpoint');
  if(sameCapture && (previous.kind==='complete' || previous.kind==='preview' && p.frame_sequence<=previous.sequence))
    return {kind:'hold'};
  return {kind:'preview',samples:p.samples_per_pixel,sequence:p.frame_sequence,capture};
}
