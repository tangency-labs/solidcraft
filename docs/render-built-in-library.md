# Built-in authored render library

The adapters below are in published source `00edaf6a`/tree `38a7f0af` and included
in CI7's document/engine/workspace suites. Full CI7 is red; no complete material
showcase or release acceptance is claimed. Native evidence uses an opaque Sample
Plate, not every library recipe. See [renderer parity](render-parity.md#qualification).
Original source-resource conformance remains separate evidence.

## Inventory and availability

The Render panel now has a library section using the existing dropdown, list-picker, disclosure, number-field and theme-token components. Search is paginated; target search returns bounded name/ordinal pages rather than mesh payloads. The same operations are available through engine commands, CLI and MCP.

| Source | Application projection | Explicit exclusions |
|---|---|---|
| 48 authored PBR surfaces | Uniform opaque assignment, or CPU/GPU built-in planar color/normal/roughness/metallic maps | Height/displacement, manufacturing geometry and true anisotropic BRDF |
| 48 SELENE appearance recipes | Original uniform opaque baseline | The advanced-target properties listed in each recipe |
| 24 HDR environment fields | Hash-verified, embedded CPU/GPU environment in a saved setup | Finite room geometry, parallax, contact floor and measured photometry |
| Numeric rectangular/sun rigs | Exact emitter conversion at an explicit subject scale and center | Passive cards require an explicitly acknowledged emitters-only variant; calibration-blocked and externally owned sun rigs refuse |
| 600 material, 280 lighting, 280 environment concepts; 24 scene and 10 quality specifications | Search and inspect the original specification and capability requirements | Not represented as complete executable presets without their required features and target bindings |

Original authoring manifests remain unchanged, including their `runtime_ready: false` source labels. The engine returns a separate projection record describing the adapter and its limitations. No mass, density, elastic property, motion parameter or manufacturing claim is inferred from a visual resource.

## Check a finish on this computer

From the repository root, run the [light meter command script](../examples/render-finish-check.json) to build an editable design.

```sh
solidcraft-cli run examples/render-finish-check.json --save render-finish-check.sc
```

Open `render-finish-check.sc` in SolidCraft to compare the same parts. Its nine components open with uniform finishes even without the optional pack. They are illustrative. No swatch, reference card or recipe in this example is a measured scattering function.

| Part | Recipe to start with | Comparison and limits |
|---|---|---|
| Knob | SURF-006 | Turn the planar tool marks by 90°. Compare brushed steel (SURF-001), milled or bead-blasted aluminum (005, 007), copper (009), brass (010) and polished steel (SELENE-AP-008). The marks do not change the cut geometry or follow a cylinder around its axis. |
| Curved rim | SURF-017 | Compare matte paint (SURF-013), powder coat (014), anodizing (018) and plated nickel (011). Vary clear coat roughness in a separate shot. The lacquer maps approximate orange peel. They do not model individual flakes or tinted layers. |
| Housing and seal | SURF-019, SURF-024 | Compare ABS grain, silicone (SURF-023), TPU (025), printed PA (044) and starter.plastic.pc-graphite-opaque. Keep the engineering resin fixed. A soft highlight alone does not establish subsurface scattering. |
| Lens | SELENE-AP-030 | The window starts opaque. Review starter.glass.clear-soda-lime and starter.glass.thin-clear as references. Use a separate optical binding for thickness, absorption and roughness. Acrylic, liquid and frosted films require their own optical inputs. |
| Deck | SURF-027 | Compare physical repeat length with the plywood edge (SURF-031). SELENE-AP-031 is a ceramic approximation. Wood pores, stone, concrete, porcelain glaze and paper print need independent evidence. |
| Cable guard | SURF-033 | Turn the weave, compare plain carbon (SURF-034), aramid (035) and the board edge (SELENE-AP-035). Weave maps and a resin coat do not certify fibers, fabric, leather or foam. |
| Board and switch | SURF-036, SURF-040 | Compare exposed copper (SELENE-AP-010), epoxy (036), FDM top skin (SURF-041) and powder-bed texture (044). An unpowered phosphor (SELENE-AP-038) needs a separate emission setting to glow. These do not simulate display pixels or curing. |

1. Read `appearance.library` → `appearances[].finish` or `render.library.list` / `render.library.describe` → `projection.finish`. A specification or physical card is reference only. For a recipe, read `methods.viewport`, `cpu_raster`, `cpu_raytrace` and `gpu_path`. Each feature gives its status and reason. Available means the installed method supports the feature subject to scene checks. Approximate identifies a reduced representation. Unavailable explains what is missing. Refresh after a device starts. An offline session can still save a shot.
2. Read `render.library.targets`. For an exact design card match, describe its `physical_profile` in `physical_profiles` and review `projection.candidate_surfaces`. These links work in both directions. A similar name or density cannot establish a grade. Choosing a candidate opens its details without assigning it.
3. Record the viewport and check CPU raster with the same camera. Expect uniform inputs only. In separate CPU ray tracing and GPU path tracing shots, bind SURF-006 to Knob with the same XY frame, scale and angle. For CPU, enable indirect lighting before combining maps with a separate optical target. Bind Lens explicitly with `render.optics.bind` and the current revision. Compare the closed boundary with a thin sheet in a copy.
4. Run `render.preflight` for each saved shot. Compare `finishes.items` by exact body name and index. Check map roles, SHA-256 bytes, frame and normal strength, then check lens IOR, absorption and thickness. The report includes all mapped and optical targets plus the first 128 bodies. Check `omitted` for others. A face override can prevent GPU roughness or metallic maps on that occurrence. Device preparation still checks optical geometry.
5. Save, reopen offline and compare the saved settings. For a missing pack, keep the original shot and unbind its maps in a copy for a uniform comparison. Restore the pack and return to the original. Compare the design material, density, `assembly.mass_properties` and `assembly.bom` with mass enabled throughout.

## Commands

- `render.library.list`: `kind`, bounded `query`, `offset`, `limit` (1..128). Returns summaries, original status, runtime projection, total and next page.
- `render.library.describe`: exact `kind` and `id`; returns the original entry and explicit variants/omissions.
- `render.library.targets`: bounded body-name query and page; returns current ordinals, names, revision and captured scene bounds.
- `render.library.appearance.apply`: `id`, `variant: "uniform_opaque"`, and 1..256 exact `bodies`. Uses ordinary appearance assignment, one undo, with explicit approximation acknowledgement.
- `render.library.surface.prepare`: `id`, exact `body_index` and `body_name`, optional origin, plane and repeat scale. Returns the built-in texture binding for an admitted CPU/GPU consumer; does not itself save a material or alter the document. The default origin is the target bounds center. Existing body IOR is retained.
- `render.library.environment.apply`: `id`, setup `name`, optional typed setup `set` patch, authored rotation/intensity and explicit `replace_environment`. Embeds the original HDR and saves the setup atomically. Requires a CPU/GPU job but no installed device or source file.
- `render.library.studio.prepare`: `id`, explicit `variant`, `center_mm` and `subject_extent_mm`. Returns numerical GPU lighting plus limitations and a geometry-clearance review requirement.
- `render.library.studio.apply`: a prepared rig request, setup name/patch and `replace_lighting_and_environment: true`. Saves the selected emitter projection in one undo. Existing environment and lights are replaced only with that explicit confirmation.

The browser enables actions only for supported categories and the selected method.
A stale target requires revalidation; a surface cannot silently replace Glass.
Built-in surfaces use stable saved body targets for CPU/GPU and retain their
encoded resources for offline reopening. Glass and opaque coats have their own
saved bindings. External file mappings keep the existing GPU temporary-input
route; the separate portable external-PNG importer is not delivered here.

## Reproducible embedded sources

`tools/render-library/generate.py` validates every included source against its manifest SHA-256 and generates `crates/engine/src/cmd/render/library_data.rs`. Use `--check` to verify that the lookup is current. No Python interpreter is required at application runtime.

The generated lookup embeds 192 eight-bit surface maps and 24 original HDR files. It deliberately excludes the 48 sixteen-bit height maps from runtime use. Those height files remain in the authored pack and its independent conformance path; they are not passed through an eight-bit color decoder.

Runtime texture identifiers use the fixed syntax `builtin://SURF-001/base_color`, with corresponding `normal_open_gl`, `roughness` and `metallic` channels. The identifier is matched against generated constants, never joined to a user-controlled filesystem path. The requested channel role must match. Capture checks the encoded digest and byte admission before retaining an immutable buffer. External files retain their existing scoped VFS route.

## Color, normal and environment conventions

Authored base color is **absolute reflectance**, not a multiplier for another body's tint. The new explicit `base_color_mode: "replace"` implements that projection; omitted/default `"modulate"` preserves existing external-map behavior. Alpha, dielectric flags, engineering material properties and emission are not replaced by a base-color map.

Roughness and metallic maps are decoded as **linear data**. Their scalar channel replaces the corresponding optical parameter. Roughness retains the renderer's existing 0.045 minimum; this is a documented transport boundary, not a claim of perfect delta reflection. Other channels remain unchanged.

The authoring normal convention is OpenGL +Y with +V toward the image top. `flip_v: true` reverses the image lookup row while preserving the world-space +V normal basis. Legacy external maps keep `flip_v: false`. Planar frames use world millimetres and preserve the authored repeat scale; the UI exposes their origin and U/V vectors.

The authored HDR longitude is `phi = 2*pi*(u - 0.5)`, while the existing renderer uses `phi = 2*pi*u`. The built-in adapter therefore adds an explicit pi-radian native rotation. The apply reply reports the author's rotation, the native rotation and the offset. Original encoded bytes and hashes do not change. The stored setup contains the native angle, so cold reopening does not need a special decoder or the original source path.

## Shared texture storage and finite admission

Up to 128 exact body bindings may share immutable captured resources. Within one capture, a file/role or built-in identifier/role is read once. `RuntimeTextures` canonicalizes identical encoded content **and role** to one immutable source; the GPU packer decodes and uploads that same identity only once. A different interpretation is never deduplicated merely because its encoded bytes match.

Unique encoded sources are bounded at 64 MiB. Native capture permits 512 MiB of unique decoded float4 base pixels; wasm retains 96 MiB. Quality-mode GPU upload stores exact source RGBA8 texels and complete linear RGBA16_UNORM mip tails; the full device buffer must fit its actual storage binding limit. The saved texture filtering option enables bounded anisotropic reconstruction and compact GPU mip storage. Existing GPU built-in maps keep LOD0 when the option is off. Native CPU maps keep isotropic mip filtering when the option is off; a missing footprint selects the coarsest mip. Geometry, packing/codec working storage, film and retained results still have to fit the finite GPU host/job budgets and device limits described in the [GPU production envelope](render-gpu-production-envelope.md). The maxima are not simultaneously guaranteed. Reusing one finish on many bodies avoids multiplying its texture payload; using many distinct finishes can still reach admission limits. No silent texture downscaling, channel dropping or CPU fallback occurs.

## Lighting conversion and remaining review

The authored rig fixture extent is 1000 mm. Positions and full emitter dimensions scale together to the requested subject extent; GPU area emitters receive half-edge vectors, not full widths. The authored incoming photon direction is negated to obtain the renderer's direction toward the sun, and angular diameter is halved to radius. Radiance remains in authored relative linear-sRGB units, not lux or watts.

A saved HDR with an authored solar disk cannot also retain an analytic sun. Applying a studio explicitly replaces prior lighting and environment to establish one energy owner. Passive bounce/flag cards are geometry, not lights; the emitters-only action explicitly acknowledges their omission. It is not advertised as a complete reproduction of a card-dependent studio. Emitter/object clearance requires review at the chosen placement; the adapter does not claim collision-free lighting geometry.

## Prepared verification

Regression sources cover catalog counts/pagination, blocked concepts, exact hashes and channel roles, absent-file HDR persistence, orientation conversion, explicit appearance approximation, unchanged engineering metadata, body identity, scalar channels, positive normal basis, actual shared source storage, GPU buffer deduplication and GPU scalar output against a linear reference. Execution results are recorded separately after the batch is frozen.

## Reviewed CPU studios and rigs

Native studio reviews accept the explicitly selected CPU or GPU method. The CPU
projection preserves sampling, adaptive allocation, profile, camera, lens, optical
bindings, maps, aging, volume and output choices. It installs the same embedded
HDR identity/rotation/intensity, passive stage and explicit exposure. Existing CPU
HDR sample count is retained, or starts at 16 when none was authored. Native
three-light compositions keep their existing 1/16 radiance gain; it is not added to
direct rig imports.

Direct CPU rigs keep exact authored achromatic area radiance and world-mm full
edges. They never retain the implicit three studio lights. The unchanged CPU area
intensity ceiling 64 means 16 of the 19 currently executable direct rigs refuse;
RIG-007, RIG-020 (Sun) and RIG-022 (black) fit this numerical projection. World,
clearance, feature and resource checks still apply. A refusal never clamps a light,
splits it, changes method or removes authored settings.

A CPU Sun review without indirect lighting offers an explicit adoption action.
It adds path depth 8, progressive 16/seed 0 only if absent, one camera sample per
pass and traced shadows. Existing progressive/adaptive/profile intent is kept;
the complete prospective setup must validate before adoption plus rig replacement
publishes as one undo. Preparing, cancelling or painting a review does not save,
start a job or save unrelated viewport navigation.

The CPU authoring engine, pointer and cold-capture renderer regressions are in the
published source tested by CI7. That scoped execution does not establish native
image quality for every rig; the recorded native scene is the opaque Sample Plate.
See [the qualification record](render-parity.md#historical-published-qualification).
