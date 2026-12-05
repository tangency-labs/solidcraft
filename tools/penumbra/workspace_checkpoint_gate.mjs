import {nativeId,sameJob} from './workspace_live_contract.mjs';

// Penumbra standard native host only: sparse_preview_passes in wavefront/mod.rs.
// "complete" means completed Quick picture, not an exportable Final request.
export function penumbraCheckpoint(status,{job,generation,width,height,samples},previous) {
  const block=(reason)=>({kind:'reject',reason});
  if (!nativeId(job) || !sameJob(status?.job,job) || status.scene_generation!==generation ||
      status.resolved?.executor!=='penumbra' || status.resolved.profile?.mode!=='preview' ||
      status.request?.width!==width || status.request.height!==height || status.options?.samples!==samples ||
      !Number.isInteger(samples) || samples<1) return block('identity');
  if (status.error || ['failed','cancelling','cancelled'].includes(status.progress?.phase))
    return block('stopped');
  const validFrame=(f)=>sameJob(f?.job,job) && f.scene_generation===generation &&
    f.executor==='penumbra' && f.width===width && f.height===height;
  if (status.progress?.phase==='completed') {
    if (!validFrame(status.frame)) return block('completed_frame');
    return previous?.kind==='complete' ? {kind:'hold'} : {kind:'complete',samples};
  }
  if (!status.preview) return {kind:'hold'};
  if (!['running','encoding'].includes(status.progress?.phase)) return block('phase');
  const p=status.preview;
  const passes=samples>12?[3,12]:samples>3?[3]:[];
  if (!Number.isInteger(p.frame_sequence) || p.frame_sequence < 1 ||
      p.samples_per_pixel!==passes[p.frame_sequence-1] || !passes[p.frame_sequence-1] || !validFrame(p.frame))
    return block('checkpoint');
  if(previous?.kind==='complete' || previous?.kind==='preview' && p.frame_sequence<=previous.sequence)
    return {kind:'hold'};
  return {kind:'preview',samples:p.samples_per_pixel,sequence:p.frame_sequence};
}
