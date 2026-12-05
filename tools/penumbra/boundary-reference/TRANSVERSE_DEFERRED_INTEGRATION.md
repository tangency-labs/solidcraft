# Transverse support through the real deferred wavefront

Qualification-only patch plan. Ordinary scene admission, touching/overlap
refusals, and native defaults stay unchanged. No promotion from a receipt,
packed shared face, application flag, or optical body/occurrence label alone.

## Patch one: use a real parked ray, and install only a proved typed hit

1. Use the existing diagnostic source generator in
   `run_deferred_glass_wavefront.py` and the real stage calls in
   `probe_deferred_wavefront.rs`. Extend the injected buffer in
   `deferred_glass_wavefront.wgsl` rather than the production bind layout.
   Preserve its all-or-nothing scan in the answering entry point: validate
   every parked slot before any claim mutates a ray.
2. Extend the pending identity (at `PENUMBRA_DEFERRED_CLASSIFY`) with immutable
   submission/capture ID, retry nonce, source corner-side and ray words.
   Bind these to ordered geometry/BVH, material, and camera digests on the
   host. At claim, compare both parked identity and the still-resident
   `ray.state.y`, `ray.medium.w`, `ray.o`, `ray.transport_low`, and `ray.d`.
   Reject stale, duplicate, malformed and partial batches; keep pending
   rays and film untouched. Do not equate array offsets to stable face
   IDs: the immutable leased manifest provides the reciprocal map.
3. The host resolves the whole retained BVH/inventory, with an exact source
   token for the prior first glass entry or already qualified reflection.
   Consume only its authenticated zero candidates and retain uncertain
   ones. For a strict transverse opaque entry require a positive first
   hit, opaque front facing, and no equally early rival. An exact tie
   between glass exit and metal, uncertain source, unknown occlusion,
   or budget limit never reaches the shade queue. The earlier finite
   receiver fixture alone does not grant source authority.
4. Extend `GlassAnswer` with typed destination and two distinct distance
   fields. `t` plus its carry/radius remains a ray parameter for geometric
   reconstruction (`Ray.at(t)`, `Hit.distance`). Distance in physical mm is
   certified separately from `t * |direction|` and only feeds attenuation.
   Do not substitute physical mm into `install_intersection` or source/
   hit anchor reconstruction. For a support face, verify the live triangle
   slot, authored occurrence, front-facing side, and declared material
   against the lease. Keep the existing GlassExit validation separate.
5. On claim, use the actual opaque triangle slot in `ray.state.y`, not
   `IDEAL_REFLECTOR_BASE`; that reserved path reads camera box planes, not
   the source triangle. Install the existing exact hit hi/low/carry and a
   one-use side-band typed claim. Do not widen regular `trace` or bypass
   opaque-in-glass error bit 16 globally.

## Patch two: shade only a claimed, qualified material

At the existing opaque-in-glass refusal point, a diagnostic build may
consume its side-band claim and call a typed support handler. First land an
absorber: multiply by Beer over the proved distance once, terminate with
zero emission, preserve alpha exactly as the production fixture defines.
Then qualify a simple reflector with explicit material n/k and incident
glass IOR (do not infer it from artistic F0). Use geometric face normal
and preserve the medium after reflection. Start the new ray on the
certified hit high/low coordinates, carry the bound radius in the separate
resumable side-band, and consume only this support face's authenticated
zero. Shade resets `ray.transport_low` at entry; restoring the certified
low word after the handler is required. Clear the claim on consumption
and do not enqueue stale, duplicate, zero-weight or rejected paths.

This first diagnostic must not use the ordinary opaque material, NEE,
or shadow branches, because those paths currently assume exterior
conditions. Do not clear the medium to make them run. A second glass leg
must pay attenuation over its own distance rather than double-charging
the incoming leg. The generic material/roughness/spectral and finite-light
work remain separately gated.

## Merge gates for the diagnostic, not authorization for ordinary execution

- Certify strict opaque-first, strict glass-first, tie and both sides of
  a sub-ULP order change; compare independent exact physical attenuation.
- In both triangle orders, check provenance, destination front facing,
  medium ownership, ray origin carry, RNG before shade, enqueue count,
  and raw linear film. Wrong facet, side, epoch, nonce or material must
  leave no contribution, including if another pending reply would pass.
- Include an active, unaffected companion path and forced queue overflow;
  compare film/RNG behavior to the same unpaused ordinary control.
- Require Radeon and software Vulkan before claiming device-independent
  qualification. Run the exact same receiver and geometry witness vectors
  without widening ordinary admission or outputting a failed Opus master.
