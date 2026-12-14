# Keeping a render session alive across shots

Use one host per device and one engine session per unchanged model. Load the
document once. Apply absolute motion before each render, resolve the scene
again and issue a new request with the current camera, lights and materials.
Wait for the job to release its work before moving to the next pose.
Reload on a document change or a failed pose update. Keep film contents,
path state, random streams and exposures local to each job.

The attached patch is the independent geometry-cache experiment against the
hybrid research renderer in #32167. It needs that private base, including
the retained crossing code. It does not install a runtime feature on main.
Apply with `git apply resident.patch` from the measured source root.
Reverse with `git apply -R resident.patch`. Set PENUMBRA_RT_PERSISTENT=1
for one immutable snapshot per device. The separate session loop lives in
the private driver. Its essential sequence is

```rust
let host = solidcraft_gpu::wavefront::tiled_final_host()?;
let mut session = solidcraft_engine::Session::default();
session.register_render_job_host(host.clone())?;
load_document(&mut session)?;
for pose in poses {
    session.execute("motion.play", &pose)?;
    let scene = session.execute("render.scene", &json!({}))?;
    let request = build_request(&scene, &pose)?;
    session.execute("render.preflight", &request)?;
    let job = session.execute("render.start", &request)?;
    save_after_completion_and_release(&session, job)?;
}
```

The helper calls stand for application-specific I/O. For replication on
another model compare this loop with a fresh session per pose while holding
the same device, seed and absolute poses. Check linear output and alpha.
The original inputs are private.

## Measurements on RX 9070 XT and RADV

Two consecutive 3840 × 2160 views, 32 samples, depth 8, seed 21027.
Reloading took 331.754 s through H.264 delivery against 296.961 s in a
persistent session. Both PNGs, both linear EXRs and the MP4 matched byte
for byte. This is one pair. Repeating on five 256 × 128 windows at native
scale took 231.016 and 82.502 s respectively. The much larger relative
saving on windows comes from paying the same CAD preparation for fewer rays.

Neither moving-view run hit the whole-geometry cache. Changing the camera
target changes camera-relative coordinates. Each frame still sent 369141280
bytes for triangles and BVH. Do not shift the origin to force reuse.
An alternative local-space BLAS per occurrence changed four of five windows
and took 84.652 s. Excluded.

On a separate 12-view control at 512 × 320 and 8 samples, remove glass at
index 5, restore it at 6 and add geometry at 8. The cache reused layout 10
times, refreshed materials twice and skipped both uploads 8 times. All
PNG and EXR outputs matched. The two orders measured 3.117 vs 3.167 s
and 3.117 vs 3.117 s (off vs on). No net timing win established for
geometry caching. Prefer session reuse first.

The hybrid baseline has its own accuracy limits. Matching its images
does not certify equivalence to classical traversal.
