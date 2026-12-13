# Do ray queries return both sides of a tagged contact?

A ray through glass can have a second material at the same distance. Accepting
the first reported triangle and terminating the query can discard that
material. This isolated Vulkan test records which material classes the query
actually enumerates, before Penumbra decides how light travels through them.
It makes no change to rendering or adapter selection.

## Run outside the application

From the repository root, copy these tests into a disposable Cargo package.
The first command that runs tests exercises the CPU fixture. The second test
requires exclusive access to an idle Radeon RX 9070 XT on RADV and experimental
wgpu ray queries. Do not set the environment variable until the GPU is reserved.
The variable only confirms operator intent. It cannot reserve the device.

~~~bash
set -eu
d=$(mktemp -d)
cp -r docs/penumbra-rt-query/tests "$d/"
cp Cargo.lock "$d/"
cd "$d"
cat > Cargo.toml <<'TOML'
[package]
name="ray-query-study"
version="0.1.0"
edition="2024"
[dependencies]
wgpu={version="30",default-features=false,features=["std","wgsl","vulkan"]}
pollster="0.4"
sha2="0.10"
TOML
cargo test --test contacts
RT_WITNESS_EXCLUSIVE=1 cargo test --test contacts -- --ignored --nocapture
~~~

## Expected observations

Each cell has two triangles. Even primitive IDs label optical surfaces and
odd IDs opaque ones. Half the pairs coincide. The others have a 0.0001 gap.
The shader forces non-opaque candidates, bypasses the excluded primitive and
collects both classes without committing or shortening the segment. Every
static or translated batch contains 1,024 rays in each expected class
(miss, opaque, optical, both). The maximum distance also rejects short rays.
For the final batch the optical layer moves behind the origins. Any stale
geometry that still reports it fails the byte comparison.

The three sizes are 131,072, 524,288 and 2,258,676 triangles. The unindexed
vertex validation envelope is three times the primitive count. One instance
moves by 0.5 while retaining the BLAS. Moving the optical vertices rebuilds
the BLAS. Setup measures wall time through the GPU fence including host work.
Each trial timestamps 32 dispatches of the same 4,096 rays. Validation reads
the final output of each trial. The SHA-256 covers one classification byte
per ray. It is not a frame hash.

These are interior rays and synthetic tags. This cannot establish watertight
edges, ordering, refraction, absorption, transmission, image quality or
video speed. A renderer still needs precise handling of uncertain interfaces.
A failed capability assertion disqualifies this test device. A product path
would also need memory admission and a classic fallback.

## Design references

- [Vulkan ray traversal](https://docs.vulkan.org/spec/latest/chapters/raytraversal.html) defines candidate and committed intersections.
- [Vulkan acceleration structures](https://docs.vulkan.org/spec/latest/chapters/accelstructures.html) motivates separating local geometry builds and instance changes.
- [pbrt-v4 wavefront integrator](https://github.com/mmp/pbrt-v4/blob/20e41fd83789f12550e2c31b2047898c9e20e46c/src/pbrt/wavefront/integrator.cpp) separates intersection, material evaluation and shadow work. This probe stops before material evaluation.
