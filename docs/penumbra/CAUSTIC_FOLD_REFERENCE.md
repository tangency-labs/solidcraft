# Fold caustic: independent light-side and receiver-side references

This first fixture isolates root coverage. A unit circular cylinder slice
reflects normally incident collimated light toward a plane at 0.4 radii.
The half-aperture angle is 0.64 rad. A ray is sampled uniformly in projected
aperture width, so interval width gives energy directly. Receiver positions
around the optical axis can have three distinct physical specular paths.

The receiver-side reference splits the analytic projection into three
monotone branches and integrates the projected aperture intervals contributing
to each pixel bin. It never evaluates inverse slope precisely at a fold,
where point density is singular but finite-width receiver bins have finite
energy. It proves the branch split on this domain from the derivative:
with c = cos(theta), the derivative has sign of
2(1 - receiver_y) - c(3 - 2c^2). The forward reference starts instead
from Cartesian aperture samples, reflects via the surface normal and
accumulates rays at the receiver without solving for roots. At most three
source intervals can map to a bin, so stratified midpoint quadrature differs
by at most three individual equal-flux samples per bin.

Run from the repository root:

```sh
cd tools/penumbra/reference
python3 -m unittest -v test_caustic_fold_reference
python3 caustic_fold_reference.py
python3 caustic_fold_reference.py --bins 257 --rays 524288
```

Six tests cover geometric equivalence, three distinct paths, ordering and
symmetry, the finite integrated fold, energy/forward agreement and invalid
inputs. The complete solution deposits 100% of normalized incident flux.
Keeping only the central branch retains 65.1297%, missing 34.8703%.
With 524,288 rays over 257 bins, the largest difference between the
independent solutions is 3.185e-6 of total incident flux in one bin,
inside the 3/524288 quadrature bound.

This is a deterministic Python spike, not Penumbra GPU transport, a
complete MNEE/VCM comparison, or a full Opus image. Use it to catch
single-root regressions before testing finite emitters, a refractive
lens, mutual occlusion, PDFs and MIS in 3-D. See the
[research queue](IMPLEMENTATION_RESEARCH_QUEUE.md) for the candidate
methods, literature and system-level acceptance.

The next reference adds [two refractive interfaces, a finite source and an opaque stop](REFRACTIVE_FOLD_REFERENCE.md).
