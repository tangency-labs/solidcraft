# Desktop Penumbra: typed quality overrides

This [separate candidate patch](desktop-typed-quality.diff) is not applied
to the native UI. It demonstrates how the existing request builder can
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
