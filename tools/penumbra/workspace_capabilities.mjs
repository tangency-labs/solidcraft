// Gates for routes, not evidence that a host/device can admit a specific shot.
export function penumbraRoutes(metadata, {optIn=false, hostState='not_started', registeredHost=null, backend='builtin'}={}) {
  const block = reason => ({quick:false, final:false, reason});
  if (!optIn) return block('not_opted_in');
  if (hostState !== 'ready') return block('host_not_ready');
  if (metadata?.schema_version!==1 || !Array.isArray(metadata.backends))
    return block('unknown_backend_schema');
  const bs = metadata.backends.filter(b=>b?.id===backend);
  if (bs.length!==1 || bs[0].availability?.status!=='available' || !Array.isArray(bs[0].executors))
    return block('backend_unavailable');
  const es = bs[0].executors.filter(e=>e?.id==='penumbra');
  if (es.length!==1 || es[0].availability?.status!=='available' || !Array.isArray(es[0].profiles))
    return block('executor_unavailable');
  // render.backends is catalog metadata. A ready device is not evidence that
  // its Penumbra host registered these routes in this Workspace session.
  if (registeredHost?.backend!==backend || registeredHost?.executor!=='penumbra' ||
      !Array.isArray(registeredHost.profiles)) return block('host_profile_unverified');
  const profile=(mode,progressive)=>p=>p?.mode===mode &&
    p.operation==='image' && Array.isArray(p.formats) && p.formats.includes('png') &&
    (!progressive || Array.isArray(p.features) && p.features.includes('progressive'));
  const intersection=(mode,progressive)=>{
    const matches=profile(mode,progressive);
    return es[0].profiles.some(matches) && registeredHost.profiles.some(matches);
  };
  const quick=intersection('preview',true), final=intersection('final',false);
  return {quick,final,reason:quick || final ? null : 'image_profile_unavailable'};
}
