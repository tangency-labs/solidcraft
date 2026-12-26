# Scanned wood: face grain and end grain

This preparation tool puts three separate PBR maps on each of two planar SolidCraft bodies: sRGB base color, OpenGL tangent-space normal, and linear roughness. It does not generate an end cut by rotating a side-grain map. A real face grain follows the fibers in the plane; a real end cut has its normal along the fibers. The tool derives a right-handed world frame for each and asks for physical U and V repeat lengths in millimeters. SolidCraft stores the imported frame in the part definition, rather than as an absolute world alignment.

Use the current rendering path only on **distinct opaque dielectric bodies without face overrides**. SolidCraft currently imports these maps by CAD body, not by face; do not use this tool to claim multiple independent cut appearances on one connected body. The normal map shades the pores; it does not displace a silhouette. This is not a coating authoring tool: do not infer a physically measured oil, lacquer, or spectral model from the images.

## Sources and license

- [Poly Haven Oak Veneer 01](https://polyhaven.com/a/oak_veneer_01), Jenelle van Heerden. The source identifies a 1.8 m wide tile and offers diffuse, OpenGL normal and roughness separately. [Poly Haven's license](https://polyhaven.com/license) states CC0. The oak roughness JPEG has an sRGB ICC metadata tag even though it is selected as a scalar roughness asset. The preparation plan must explicitly approve removing that tag from the grayscale codes, without changing their values; the receipt records this.
- [ambientCG Tree End 003](https://ambientcg.com/view?id=TreeEnd003) is labeled **Approximation** by the source. It is an independent end-grain proxy, not a confirmed cross-section of the Oak Veneer specimen and not verified walnut. [ambientCG's license](https://docs.ambientcg.com/license/) states CC0. The asset includes an opacity map. Use only a hash-pinned, fully opaque crop for this prototype. The 1K JPG validation sample used original pixel bounds [230, 230, 794, 794), where every opacity value was 255. Referenced CAD demo scale on this crop was a deliberately chosen 22 mm coupon repeat; it is **not** known source scale.

The original source maps and authored CAD are not bundled. The gallery includes a new Penumbra render derived from the licensed oak maps. The preparer preserves source pages and hashes in a local receipt but a manifest's license declaration is not a license certification. For coherent closeups of a single species, prefer paired photographs or scans of both cuts from the same board. Test at grazing light, at macro distance and as a whole product; match board scale, surface finish, lighting and exposure.

## Prepare and import

Create two opaque CAD coupons and assign each an opaque PBR base with metallic 0 and a non-index-matched dielectric IOR before running the native renderer. Capture current body IDs with:

    solidcraft-cli exec --in coupons.sc render.scene '{}' > inventory.json

Build a JSON manifest with version 1, setup name, a three-vector fiber_axis, and both keys side and end under cuts. Each cut requires:

- exact body_index, body_name, and stable_target from the inventory
- two repeat_mm numbers, world_origin, world_normal and normal_strength in [0,1]
- side: map_grain either u or v, world_u null; end: map_grain null and world_u a tangent reference
- source object with author, HTTPS source page and license set to CC0-1.0
- maps keyed by base_color_srgb, normal_opengl and roughness_linear. Each entry has a local file basename, original sha256 and encoding equal to its role. Set strip_srgb_tag=true only on a confirmed scalar roughness map to keep decoded numeric codes rather than applying a generic color conversion.
- optional opaque_crop with box_px, opacity_file and opacity_sha256. Check that the selected crop is inside all source maps and the fully opaque region; repeat_mm is the repeat of the **cropped tile**, not of the entire image. Use only JPEG or PNG with matching dimensions; select up to 1024 pixels per axis. The result is a planar material, not a seamlessly reconstructed solid. At smaller device atlas budgets, prepare explicit lower-resolution maps first rather than relying on hidden resizing.

Run:

    python3 tools/penumbra/wood_materials.py ASSET_DIR wood-plan.json inventory.json PREPARED
    solidcraft-cli exec --in coupons.sc --save side.sc render.surface.import "$(cat PREPARED/side-import.json)"
    solidcraft-cli exec --in side.sc --save wood.sc render.surface.import "$(cat PREPARED/end-import.json)"
    solidcraft-cli exec --in wood.sc render.settings.get '{"name":"Wood Cut Study"}'
    python3 tools/penumbra/checks/check_wood_materials.py -v

Use new paths and the actual setup name when following these commands. The tool does not launch a renderer, fetch external files, or change the default. It records both source and prepared SHA-256 values, bounds resources, and rejects swapped roles, stale or ambiguous targets, mismatched sizes, same source maps reused for side and end, and a crop with partial alpha.

## Validation to date

Eight CPU contract tests passed. The two official reference packs above were exercised with local downloads. Six uniquely pinned prepared textures imported into one normal SolidCraft design. Moving the original prepared directory out of the way and reopening reproduced both saved bindings; all six embedded resource blobs matched their prepared SHA-256 values. This proves content-addressed asset preparation and CAD persistence, not native Penumbra render quality or the realism of a material library yet.


## Native photographed oak fixture

A distinct 1100 × 700 × 18 mm board was rendered through the saved-setup path on Radeon and software Vulkan, using the official 1800 mm texture repeat. The first 512 px triplet exceeded the bounded 16 MiB atlas by 2688 bytes and was correctly refused. The explicit 480 px preparation preserves the scale and all three roles: color is averaged in linear and re-encoded in sRGB, normal vectors are averaged and renormalized, and roughness is averaged as scalar data. Run `tools/penumbra/fit_wood_atlas.py PREPARED_IMPORT.json NEW_DIRECTORY --size 480` on an existing prepared import if it needs the same treatment. The tool verifies its original SHA pins and leaves the input files and frame unchanged.

The [native oak render](gallery/scanned-oak-veneer.jpg) and [fixture receipt](../../tools/penumbra/evidence/saved-workspace-native.json) demonstrate real photo-based veneer inputs, not a fully qualified matched oak end cut or measured coating library.
