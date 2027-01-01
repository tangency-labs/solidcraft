# Directional surface samples

In Material, duplicate a material or edit a design material. Enable **Embed surface
sample** and paste a JSON object as below. Open the sample to compare the readings
and the diffuse fit. **Use fitted opaque color** replaces the draft appearance with
an opaque sRGB color. Save commits the draft. Discard leaves the design alone.

The table describes a supplied finish, independent of the engineering grade,
density, card sources and material appearance. Assignment uses the existing
`material.assign` command. Body and face appearance overrides still take priority.
Saving the table alone changes neither the appearance nor any renderer.

## Permission and sharing

Only embed data you have permission to reproduce and redistribute, including the
source and conditions. The permission field records your declaration. SolidCraft
does not verify rights, provenance or measurement quality. Use `synthetic` for
generated data. Choose `measured` only for actual measurements. Keep private or
restricted data outside the design. Text fields are descriptions, never fetched.

The design embeds the original numeric readings, including missing cells. Anyone
with the design can read them. Turning off embedding and saving removes this copy,
but undo history and earlier copies may retain it. Review the sample before sharing.
The table stays in the design. A material library copy, exported appearance or
render is no substitute for the table. The fit omits texture, directional detail and
spectral variation. AxF, spatially varying data and spectral conversion require
separate specifications and rights checks. No external reader is used here.

## Table

The following example is deliberately sparse. Indices run from 0 to 7 on both
axes. Both directions point away from the surface. In a right-handed frame with
normal +Z, the tangent starts on +X and turns counterclockwise about +Z by
`tangent_deg` (0, 90, 180 or 270). The bitangent is Z cross tangent.
Directions 0–3 are 30° from the normal, at azimuths 0°, 90°, 180°, 270° from
the tangent. Directions 4–7 use the same azimuths at 60°. Each row is one
incident direction. Its eight outgoing cells are missing (`null`) or three
linear sRGB BRDF components in inverse steradians, finite and in [0, 1000000].
At least one cell is required. Source and conditions each take 1–256 UTF-8 bytes
of nonblank text without control characters. The editor accepts up to 8192 characters.

```json
{
  "source": "Synthetic grey with one directional peak",
  "conditions": "Unit white directional light, viewer beside the light",
  "kind": "synthetic",
  "permission": "embed_and_redistribute",
  "frame": "z_up_30_60",
  "tangent_deg": 0,
  "unit": "sr^-1",
  "linear_srgb": [
    [[0.8,0.8,0.8],[0.16,0.16,0.16],null,null,null,null,null,null],
    [[0.16,0.16,0.16],[0.16,0.16,0.16],null,null,null,null,null,null],
    [null,null,[0.16,0.16,0.16],null,null,null,null,null],
    [null,null,null,[0.16,0.16,0.16],null,null,null,null],
    [null,null,null,null,[0.16,0.16,0.16],null,null,null],
    [null,null,null,null,null,null,null,null],
    [null,null,null,null,null,null,[0.16,0.16,0.16],null],
    [null,null,null,null,null,null,null,null]
  ]
}
```

Pass this object as `surface_sample` to `material.create` or `material.edit`.
Omit to keep it on edit, or pass null to clear it. Rename carries the sample.
Deleting a material removes its sample, even if a replacement takes its place.
`material.inspect` returns the table and `surface_analysis` when present.

## Reading the comparison

- Missing index pairs are listed in the table frame. Reciprocity assumes the
  same medium on both sides of each swapped reflection path. The report gives
  the largest absolute channel difference across distinct observed pairs.
- The two rings sample the midpoints of equal intervals in sin²(theta).
  Each complete outgoing row approximates reflected energy by summing each
  channel with weight π/8. Above 1 suggests excess energy. Sparse quadrature
  can miss narrow peaks or overestimate them. Neither check certifies a surface.
- The diffuse fit minimizes unweighted squared error on available off-diagonal
  cells. Reflectance is π times their channel mean, clamped to [0, 1].
  The withheld RMSE compares the fit divided by π with available diagonal
  cells across all RGB channels in inverse steradians. No training cells means
  no fit. No test cells means no error estimate. A dash means unavailable.
- At each probe the light and viewer coincide. The left swatch is the supplied
  BRDF times the cosine of incidence. The right uses the diffuse fit under the
  same unit white light. Swatches clip to sRGB display range. Numbers below
  give linear RGB before clipping. These are discrete probes, independent of
  renderer support. The flat coupon uses four azimuths at 30°. A cylindrical
  edge about Y samples normals tilted −60°, −30°, +30°, +60° towards +X,
  with the viewer on +Z. Turning the tangent to 90° moves the example peak
  to the second flat probe. A table filled with 0.5/π stays invariant.
