# Expanded Opus V perimeter

This is an additive benchmark revision. The original Opus IV container,
its 511 source bodies and its saved setup are not edited. On the Opus V
perimeter route, first build the original four stations and the existing
backdrop, then fit the additional stations outside the saved body AABBs,
existing stations and sampled road corridor. Both the placement check and
the final audit share the same 344 adjacent-pose vehicle envelope
calculation; the final check still tests every retained road triangle
against all obstacle bodies. This is sample-based clearance evidence,
not a continuous physical collision/dynamics proof.

## Case coverage

| Zone | New technical/material stress |
| --- | --- |
| Hardwood | Curved and bookmatched procedural grain, waxed oak, oiled walnut, pale maple, exposed plywood layers and inlays. Thirteen scattered clusters add warped boards, mixed-color offcuts, tapered barked halves and broken laminate edges with different tip and yaw. This is generated geometry, not species-matched photographic texture data. |
| Track and pits | Molded plastic, tire stacks, earth, faceted mineral specimens, concrete and cement stands, amber lamp diffusers, open maintenance bay, tools, trolley jack and spare wheels. |
| Track surface | Stable road mesh identities with a wet-to-dry dielectric/clearcoat gradient controlled by scene phase; geometry does not move. This is a material-layer test, not a shallow-water or tire simulation. |
| Industry | Three stepped columns, reactors, tanks, louvered cooling, platforms and pipes, plus distinct multi-level line banks. The network adds 108 mains and 60 branches and drops, compared with three main trunks in the initial compact demonstration. Geometry is an original, fictional visual exhibit, not a process design. |
| Logistics | A bounded overhead crane: 130 mm trolley travel, 34 mm hoist travel and mild lateral sway in local coordinates; endpoint geometry closes and the internal test samples 65 phases. |
| Characters and terrain | Chiseled stone with Tux, two worm-like characters, Pac-Man and a pixel invader; staggered opaque 3D-printed trees with procedural layers and seams; three festive camel riders; small robot fans on the trackside. |
| Hero instrument | Original procedural single-cut 1959 Les Paul-style guitar, carved figured-maple cherry burst, bound mahogany, rosewood fretboard, nickel bridge and stopbar, two covered humbuckers, amber knobs, 22 frets at equal-temperament intervals and six modeled strings. The companion humanoid has an articulated industrial silhouette, segmented holding hands, an enclosed dark visor and contrasting mechanical and painted surfaces. Neither model is an official replica. |

The hero instrument uses the
[Gibson 1959 Standard Reissue reference](https://www.gibson.com/products/gibson-custom-1959-les-paul-standard-reissue-factory-burst-gloss?view=gibson)
for material/hardware appearance and the full-size scale family. The
humanoid is loosely inspired by contemporary designs such as
[Unitree G1](https://www.unitree.com/g1/), not by copied CAD, firmware or
assets. All mesh generation is local and deterministic.

## Verification and render limits

- Sixteen Rust checks on the assembled example passed, including wood
  and terrain closure admission, carved outlines, fretting/scalar material
  checks, exact repeatability for printed tree variants, geometry budget
  and placement of the industrial network, and time-dependent crane and
  wet-road controls. The corrected guitar uses the manufacturer’s
  628.65 mm scale length against a 1,320 mm humanoid reference, not the
  previous visually chosen proportion. A conservative triangle-overlap
  check covers the combined meshes and rejects a crossing before
  export. The normal and profile views were rendered on Radeon. The
  overlap check is not a dynamic hand-contact solver or a proof against
  fully enclosed geometry with no crossing surfaces.
- Radeon isolated prop images show verifiable geometry and physical
  materials separately from the whole scene. The full authored Opus
  glass-contact constraints are not satisfied by this change. A camera
  may still trip the known medium ownership faults even after camera
  rebasing is decoupled in a diagnostic build. Any whole-scene look
  image made with opaque optical proxies is marked as a visual draft,
  not a transmissive or denoised master.
- The assembled latest revision contains 955 bodies (all 511 original
  bodies preserved) and 1,075,447 triangles in 40 new perimeter
  stations, with 11.49 mm minimum swept clearance across the 344
  intervals and 12.60 mm static road-to-obstacle clearance.
- The placement report records both sampled road centerline and swept
  vehicle clearance per station. The bench is not a continuous wet
  surface or tire-contact simulation. Lamp models are visible objects,
  not newly registered emissive light sources.
- No changes to the installed application, legacy/default engines,
  or the underlying Opus IV design. Full native 8K and the authored
  animation remain separately gated.

The reviewed whole-scene presentation pass ran on RX 9070 XT at 1600 ×
900 and 16 spp, with no denoising. It exported the PNG and linear EXR
with all 955 bodies present, including all 40 placed stations and 13
scattered wood clusters. This explicit layout pass uses opaque proxies
for 30 translucent appearances and omits the native aging settings;
it does not certify the authored optical or weathering workflow. The
original authored setup and archived Opus IV source remain unchanged.

## Stage-wide wood offcuts and FDM forest

The scene contains exactly 256 loose wood pieces and 512 FDM trees,
including the 78 offcuts and 20 larger trees already in their authored
stations. New placements use fixed seeds and quotas in twenty sectors:
wood crosses open interiors and outer districts, while the little trees
form loose, irregular groves with scattered outliers. Their material
batches preserve optical scene capacity without compromising individual
placement checks. Both the silhouette and the relief are geometric, not
just color or a smooth artist texture.

Construction verifies that every generated vertex lies in its piece's
reserved footprint, each piece rests within 0.30 mm of the stage plane,
and no triangle connects unrelated footprints. The original source
bodies, station footprints, sampled track centerline and the swept
envelope of adjacent car poses constrain placement. The final circuit
audit uses each of the 670 new footprints, not the AABBs of shared
material batches. This is a conservative sampled clearance check, not a
continuous vehicle-physics simulation.

The reopened derivative contains 967 bodies and 1,201,763 triangles.
The extra wood contributes 31,852 triangles, and the extra FDM trees
94,464. The more restricted sectors remain clear where existing bodies
occupy the ground. The track and 344 sampled car envelopes retain at
least 3.85 mm and 8.00 mm modeled clearance, respectively. All 18
gallery/example unit tests passed, including wood grounding and tree
determinism. Opus IV's 511 stable body records and its original saved
render settings remain unchanged.

The Radeon RX 9070 XT composition diagnostic completed the 1.20-million-
triangle scene at 1536 × 864 and 12 samples per pixel in 40.3 seconds
(render and export). This saved both PNG and raw linear EXR. The diagnostic
uses opaque stand-ins for thirty glass appearances and omits the native
aging effects; it is not the final optical render or an 8K qualification.

## Trackside story, zoned illumination and chase camera

The dropped crate and startled pit robot occupy a measured clear verge.
Five of the already budgeted wood offcuts form the scatter ahead of the
crate. The lamp housings are geometry and the two separate rectangular
emitters under the lenses are real lights. Both counts (256 wood scraps,
512 FDM trees) remain unchanged. Generators reserve sightline clearings
rather than removing trees. Two rubber finishes form irregular skid
streaks clipped to the actual triangulated and banked track surface,
without adding marks to airborne sections or changing the route.

The saved **Opus V Story** shot uses a warm workshop light, a cold
industrial light and the two localized verge lamps. The eighth punctual
slot contains a narrow source aimed at the actual chicane lens center.
Its power rises and falls with the chase frame; this configuration does
not certify a visible participating-medium shaft or refractive caustics.
The original Opus IV saved rig is unchanged.

**Opus V Chase** and the accompanying `story-cameras.json` record 29
camera poses tied to the existing vehicle telemetry, with no synthetic
interpolated vehicle frames. Roof sightlines and framing were tested for
the pose sequence; the pit and guitarist are separate cutaways. The
`render-story` example command exports those angles and three chase
keyframes; `render-chase` attempts the whole diagnostic sequence at reduced
resolution. Both commands use opaque glass stand-ins and do not write
the source project or claim an optics master.

The reopened story derivative contains 981 bodies and 1,204,191
triangles, preserving the 511 stable Opus IV body records. The full audit
still measures 3.85 mm minimum static track clearance and 8.00 mm minimum
across the 344 sampled car-envelope intervals. The complete checked
example passed all 22 CPU tests.

Radeon RX 9070 XT completed all six composition stills: overview, the
two character cutaways, and chase frames 51, 60 and 69. Each has a PNG
and a raw linear EXR. The chase frames use different real vehicle poses
and time-dependent spot intensity. Thirty optical materials were
temporarily shown as opaque, and aging was omitted in these diagnostics.
