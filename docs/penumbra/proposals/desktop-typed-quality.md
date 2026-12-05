# Desktop Penumbra: typed quality overrides

This [separate candidate patch](desktop-typed-quality.diff) is now integrated on the opt-in native UI path. The historical
patch no longer applies to that same updated source. It demonstrates how the existing request builder can
preserve a clean named GPU shot and use the exact typed inline job when a
user changes only samples and depth. A transient project uses the existing
portable/runtime bridge so coats and optics are not silently discarded and
runtime-only state keeps its usual checks. It does not change the default.

The headless contract protects authored color, HDRI resources, transparency,
optical and material bindings, and existing advanced options. The preview
regression also prevents a completed old job from suppressing checkpoints
of a replacement with an independent identity and sequence.

Before applying the candidate: compile the desktop, then test named vs
inline requests in a real closed/reopened project, walk the detached
draft and runtime-only file/ordinal cases, and verify unsupported requests
still fail without fallback or mutation. Check that the retained linear
master setting follows the user's authored saved job in manual mode and
that explicit Final still yields a valid master on the actual executor.

An extracted Rust request function compiled against the real SolidCraft
engine/doc libraries and passed two tests, including a real named settings
round-trip. The host/UI bridge was stubbed. This is not a full app build.


The actual Linux desktop crate passed a combined offline cargo check with
the catalog and typed override, tiled prepared capsule and bounded queue
retirement. This qualifies compilation, not launching or GPU rendering.
