# Native producer-side receipt contract

The isolated Rust reference in `qualify_opus_receipt.rs` generates the existing
`penumbra-opus-v-tile-v1` format from a bounded sequence of completed native
observations and a same-epoch readback. It does not write artifacts, invoke a
render, alter general production admission or certify a synthetic event as
real. Integrate with a trusted private runner only.

## Hook points

1. **Scene capture/reset.** Use the actual prepared scene/render pipeline hashes,
   adapter info, and the same camera bytes passed to `Run::new` or
   `Run::reset_tile`. Construct one single-use producer per successfully reset
   tile. Allocate a nonzero monotonic tile epoch from the private runner. Abort
   if requested options and runtime mode disagree. Pin the full-frame job
   manifest; do not produce a new one from a completed observation. The helper
   decodes the current camera ABI, checks byte count, tile dimensions, full
   frame dimensions, tile origin, seed and reset ordinal. It normalizes only
   raster tile dimensions and origins, so clipping at an edge preserves the
   full-frame camera digest and real changes to basis/optics do not.
2. **Submission completion.** On each successful `Run::pass` after
   `wait(queue.submit(...))` and the increment of `self.sample`, pass the
   actual uploaded ordinal, resulting sample count, submitted full-tile pixel
   count, exact tile and epoch. Never infer this ledger from an aggregated
   progress counter. On GPU failure, cancellation, reset, invalid diagnostic or
   missing pass observation mark the producer failed, never retry on that
   epoch. A skipped, stale, duplicated, reordered or selective pass permanently
   poisons it.
3. **Mapped film.** In `Run::snapshot_with_region`, after successful staging
   map/wait but before normalization or `readback.unmap`, forward the bounded
   whole mapped film to `finish_mapped`. The caller must provide observed
   diagnostics for the same epoch and pass domain, not counters fabricated
   from options. The present shader already encodes a sticky negative sentinel
   in film R from its recorded `state.w`; the mapped-film path independently
   rejects it. A trusted runner still must supply actual observed diagnostics
   for the six categories, including any needed supplemental counters not
   exposed by the current snapshot API. Missing counters cause refusal.
   Perform readback before `merge_tile` or display conversion.
4. **Artifact publication.** On success, the Rust result contains transparent,
   normalized scene-linear RGBA32F bytes and a hash-bound receipt. Write them
   inside the private qualification directory; publish the JSON only after
   writing and closing the linear artifact. Incomplete writes are not
   considered completed regions by the Python auditor. Neither side executes
   an export, authorizes delivery or runs OIDN.

## Verification

Compile `test_qualify_opus_receipt.rs` with Rust 2024 and the project's
`serde_json` and `sha2` dependencies. Run its binary with this reference
directory as its working directory so it can invoke
`qualify_opus_regions.py`. The end-to-end synthetic protocol test writes and
verifies nine full native-sized float32 buffers (three clipped edge tiles), but
touches no real asset, private census, adapter or GPU. The expected result is
region gate success for synthetic evidence only, with denoise and export both
withheld. Bad ABI, altered camera fields, failed state, stale/missing events,
silent diagnostics, wrong readback length, injected sticky sentinel and invalid
alpha are exercised separately.

`qualify_opus_receipt_layout.rs` optionally checks the stated byte span and
both normalized ranges directly against Naga's parsing of the actual
`crates/gpu/src/wavefront/wavefront.wgsl` camera declaration. It needs the
project's Naga dependency in addition to the two dependencies above.
