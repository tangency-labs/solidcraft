# Web Cleats: double or single angle cleats on a beam web (#45500)

Status: stage 1 (design page, kernel-free layout maths and detailing checks; no feature yet).
Part of #22531.

## 1. What and why

In structural steelwork, a simple shear connection often joins the end of a beam to a column
flange, a column web or a girder web using two rolled angles placed back to back on the beam
web — or a single angle on one side. Each cleat bolts to the beam web along one leg and to the
supporting face along the other, leaving a small erection gap between the beam end and the
support face.

Today SolidCraft has:
- **Mounting Plate** (`frame.plate`): one flat plate on one face, never cuts holes in members.
- **Gusset** (`frame.gusset`): a triangular plate between two faces, without fasteners.
- **Joint Plate** (`frame.joint_plate`): a flat plate over coplanar rectangular hollow sections
  meeting at a truss node.
- **Endplate Connector** (`frame.end_plate`): a plate welded to the beam end and bolted to the
  mating face.

None of these places back-to-back angle cleats on a beam web or checks their root-fillet
clearances, 3D bolt-to-bolt interference inside the angle corner, and support-side fit. Today
every angle, erection gap and through-hole has to be modelled by hand.

**Web Cleats** fills that gap. From the beam web, support face, angle size, bolt envelope and
layout dimensions, it computes the cleat extents, hole positions on both legs, grips,
clearances and a list of geometric and detailing findings.

**Success:** a fabricator picks a beam end and a support face, chooses an angle size (such as
`RSA 90x90x10`, already in `crates/doc/src/frame_sizes.rs`) and bolt layout, sees immediately
whether anything clashes or breaks a detailing limit, and gets the cleat bodies, end gap and
holes in one timeline step.

## 2. Goals, non-goals, anti-goals

**Goals**
- Double angle cleats back to back (`Both`) or a single angle cleat (`Positive` or `Negative`)
  bolted to a beam web and to a support flange (`Flange`), column web (`Web`), or girder web
  (`GirderWeb`).
- Pure, deterministic, kernel-free layout geometry in `cad_geom::cleat_layout` covering frames,
  extents, hole centres on both legs, root-fillet clearances, 3D bolt-to-bolt clash detection
  and wrench clearance.
- Clear geometric and constructability checks in `solidcraft_feature_frames::web_cleat`,
  supporting both entered-dimension checks with no rule set (stage 2) and shared frame
  fabrication rules later (stage 4, reusing `crates/doc/src/joint_rules.rs` from #31890 without
  duplicating rule tables).
- Everything is a command once the feature lands in stage 2, with a read-only check command
  (`frame.web_cleat.check`) returning the same findings list to the dialog, scripts and agents.

**Non-goals (this design)**
- **Strength design:** no bolt shear, bearing, block tearing, angle bending, web buckling or
  moment-rotation capacity checks. Checks are purely geometric and constructability checks
  (clearances, edge and end distances, 3D clashes).
- Skewed (non-perpendicular) beam-to-support connections or bent cleats. Stage 1 requires the
  beam web plane and support plane to be perpendicular (`|n_web · n_sup| <= 1e-6`).
- Beam-to-girder flange coping (notching). That is separate work.
- Fastener solid catalogues or bolt-length selection inside `feature-frames`: stage 1 takes the
  bolt hole diameter, bounding radii and corner protrusions as plain millimetre inputs.

**Anti-goals**
- **Claiming compliance.** The tool never says a connection *complies* with a design standard.
  It reports measured distances against entered or rule-set limits as a fabrication aid.
- **Copying standards' text.** Standards are cited only by number, clause and edition
  (`EN 1993-1-8:2005`, `EN 1090-2:2018`, `EN 10056-1:2017`, `ISO 7089`).
- **Changing existing defaults or features.** Endplate Connector, Joint Plate, Gusset and
  Mounting Plate are untouched. `Changes a default: no`.
- **Blocking the user when no rule set is active.** With default empty `FabricationLimits`,
  only geometric fit and clash checks run.

## 3. Coordinate frame (mm)

All connection geometry is expressed in a right-handed orthonormal frame `F`:

- **Origin `O` (`0, 0, 0`):** where the beam centreline meets the support face.
- **`+x` (`beam_x`):** along the beam axis away from the support face. The support face lies on
  `x = 0`; the support body lies in `x <= 0`; the beam starts at `x = gap` (default 10 mm).
- **`+y` (`lateral_y`):** across the beam web. The beam web occupies `y in [-t_w / 2, +t_w / 2]`.
  The positive cleat sits on `y >= +t_w / 2`; the negative cleat sits on `y <= -t_w / 2`.
- **`+z` (`up_z`):** vertically along the beam web depth (`beam_x x lateral_y = up_z`). `z = 0`
  lies on the beam centreline.

### Local placement frame of each cleat

Each cleat has its heel along `(x = 0, y = ±t_w / 2, z in [-L / 2, +L / 2])` and its two legs
lying in the first quadrant `(u >= 0, v >= 0)` of its own right-handed section plane:

| Side | Plane origin in `F` | `u` axis (web leg) | `v` axis (support leg) | Normal (`u x v`) |
|---|---|---|---|---|
| `Positive` (`+y`) | `(0, +t_w / 2, 0)` | `+beam_x` | `+lateral_y` | `+up_z` |
| `Negative` (`-y`) | `(0, -t_w / 2, 0)` | `+beam_x` | `-lateral_y` | `-up_z` |

Both cleats therefore share the same 2D L-section (`u in [0, leg_web]`, `v in [0, leg_sup]`,
thickness `t`, inner root fillet `r1` at `(t, t)`), extruded symmetrically over `[-L / 2, +L / 2]`
along the plane normal. This works identically for equal (`leg_web == leg_sup`) and unequal
angles.

## 4. Parameters and geometry

### Inputs (all lengths in mm)

- **Beam:** web thickness `t_w`, straight web depth `d` between root fillets, flange width `b`.
- **Support:** `SupportKind` (`Flange`, `Web` for a column web, or `GirderWeb` for a girder web),
  bolted element thickness (`t_f` or `t_w`), flange width, support web thickness, support root
  radius `r1`, support web straight depth, and optional available support height.
- **Angle cleat:** web leg `leg_web`, support leg `leg_sup`, thickness `t`, inner root fillet
  radius `r1`, sides (`Both`, `Positive`, `Negative`). Equal angles such as `RSA 90x90x10`
  (`leg = 90`, `t = 10`, `r1 = 11`) are already in `crates/doc/src/frame_sizes.rs`.
- **Layout:** number of vertical bolt rows `n_rows` (`1..=64`), pitch `p1`, end distance `e1`,
  web-leg gauge `g_web`, support-leg gauge `g_sup`, erection gap `gap` (default 10 mm).
- **Bolt envelope:** hole diameter `d0`, web-bolt and support-bolt bounding radii inside the
  cleat corner (`web_bolt_radius`, `sup_bolt_radius`), support-bolt bearing radius on the far
  side of the support element (`sup_bolt_back_radius`, e.g. washer/nut), web-bolt protrusion
  along `±y` past the inner web-leg face, support-bolt protrusion along `+x` past the inner
  support-leg face, and optional socket outer radius.
- **Detailing limits (`FabricationLimits`):** optional `min_end_distance`, `min_edge_distance`,
  `min_pitch`, `min_gauge`, `max_edge_distance` and `max_pitch`. All default to `None`.

### Core formulas

- **Cleat length:** `L = (n_rows - 1) * pitch + 2 * e1`.
- **Symmetrical row heights:** for `i` in `0..n_rows`, `z_i = ((n_rows - 1) / 2 - i) * pitch`
  (top to bottom, symmetric about `z = 0`).
- **Support bolt gauge:** `w = t_w + 2 * g_sup`; each support bolt line sits at
  `y = ±(t_w / 2 + g_sup) = ±w / 2`.
- **Bolted grips:** `web_grip = t_w + sides.count() * t` (`t_w + 2t` for two cleats, `t_w + t`
  for one cleat); `support_grip = t + support_thickness`.
- **Extents in `F`:**
  - `+y` cleat: `x in [0, leg_web]`, `y in [+t_w / 2, +t_w / 2 + leg_sup]`, `z in [-L / 2, +L / 2]`.
  - `-y` cleat: `x in [0, leg_web]`, `y in [-t_w / 2 - leg_sup, -t_w / 2]`, `z in [-L / 2, +L / 2]`.
- **Hole centres in `F`:**
  - Web leg: `(g_web, 0, z_i)` on the beam web mid-plane, and `(g_web, ±t_w / 2, z_i)` on each
    present cleat's outer web-leg face.
  - Support leg: `(0, ±(t_w / 2 + g_sup), z_i)` on the support face and
    `(t, ±(t_w / 2 + g_sup), z_i)` on the cleat's inner support-leg face.
- **Angle root-fillet clearance:**
  - Web leg: `g_web - (t + r1 + web_bolt_radius)`.
  - Support leg: `g_sup - (t + r1 + sup_bolt_radius)`.
- **3D bolt-to-bolt clash inside the cleat corner:**
  - `x_clearance = (g_web - web_bolt_radius) - (t + sup_bolt_protrusion)`
  - `y_clearance = (g_sup - sup_bolt_radius) - (t + web_bolt_protrusion)`
  - `z_clearance = |z_web - z_sup| - (web_bolt_radius + sup_bolt_radius)`
  - The two bolts clash if and only if all three clearances are strictly negative beyond `EPS`
    (`1e-9` mm).
- **Wrench / socket clearance (when `socket_radius` is provided):**
  - Web leg needs `t + max(r1, sup_bolt_protrusion) + socket_radius`.
  - Support leg needs `t + r1 + socket_radius`.

## 5. Refusals and geometric checks

### Input refusals (`Err(Refused)` / `None`)

Invalid or hostile parameters are refused before any layout runs, never panicking:
- any non-finite number (`NaN`, `±Inf`) or connection dimension exceeding `1e5` mm;
- `n_rows == 0` or `n_rows > 64`;
- non-positive thickness, leg width, beam web depth, beam width, gauges, end distance, pitch
  (when `n_rows > 1`), bolt radii, or hole diameter `< 1.0` mm;
- any bolt bearing radius (`web_bolt_radius`, `sup_bolt_radius`, `sup_bolt_back_radius`)
  smaller than `d0 / 2`;
- negative `gap`, `angle_root_radius`, `support_root_radius`, or bolt protrusions;
- `angle_leg_web <= angle_thickness` or `angle_leg_sup <= angle_thickness`;
- inconsistent optional limits (e.g. `min_edge_distance > max_edge_distance`);
- non-orthonormal planes, planes not perpendicular within `1e-6`, or degenerate orientation hints.

### Geometric and detailing findings

| Check code | Severity | Condition |
|---|---|---|
| `CleatTooTall` | Error | `L > beam_web_straight_depth` |
| `HoleOffWebLeg` | Error | `leg_web - g_web < d0 / 2` |
| `HoleOffSupportLeg` | Error | `leg_sup - g_sup < d0 / 2` |
| `WebLegEdgeTooSmall` | Error | `leg_web - g_web < min_edge_distance` |
| `SupportLegEdgeTooSmall` | Error | `leg_sup - g_sup < min_edge_distance` |
| `EndDistanceTooSmall` | Error | `e1 < d0 / 2` or `e1 < min_end_distance` |
| `PitchTooSmall` | Error | `n_rows > 1` and (`pitch < d0` or `pitch < 2 * max(web_bolt_radius, sup_bolt_radius, sup_bolt_back_radius)` or `pitch < min_pitch`) |
| `GaugeTooSmall` | Error | `Both` cleats and (`w < d0` or `w < 2 * sup_bolt_back_radius` or `w < min_gauge`) |
| `HoleOffBeamWebEnd` | Error | `g_web - gap < d0 / 2` |
| `BeamWebEndTooSmall` | Error | `g_web - gap < min_end_distance` |
| `RootRadiusWeb` | Error | `g_web < t + r1 + web_bolt_radius` |
| `RootRadiusSupport` | Error | `g_sup < t + r1 + sup_bolt_radius` |
| `BoltClash3d` | Error | `x_clearance < 0` and `y_clearance < 0` and `z_clearance < 0` |
| `HoleOffSupportFlange` | Error | `Flange`: `(support_width - w) / 2 < d0 / 2` |
| `SupportFlangeEdgeTooSmall` | Error | `Flange`: `(support_width - w) / 2 < min_edge_distance` |
| `SupportFlangeRoot` | Error | `Flange`: `t_w / 2 + g_sup < support_web_t / 2 + support_r1 + sup_bolt_back_radius` |
| `SupportWebTooNarrow` | Error | `Web` (column web): `max(beam_width / 2, lateral_reach) > support_straight_depth / 2` |
| `GirderWebTooShallow` | Error | `GirderWeb`: `L > support_straight_depth` |
| `SupportWebBoltFit` | Error | `Web`: `t_w / 2 + g_sup + max(sup_bolt_radius, sup_bolt_back_radius) > support_straight_depth / 2`; `GirderWeb`: `(n_rows - 1) * pitch + 2 * max(sup_bolt_radius, sup_bolt_back_radius) > support_straight_depth` |
| `EdgeTooLarge` | Warning | cleat end/edge or support flange edge `> max_edge_distance` |
| `PitchTooLarge` | Warning | `pitch > max_pitch` (`n_rows > 1`) or `w > max_pitch` (`Both`) |
| `WrenchClearanceTight` | Warning | socket radius tighter than `g_web` or `g_sup` (when no root or bolt clash) |
| `SupportTooShort` | Warning | `support_height < L` (when `support_height` is supplied) |

## 6. Architecture and layering

This design follows the same split as Joint Plate (`docs/design/joint-plate.md` §7):

| Layer | Crate / file | Responsibility |
|---|---|---|
| Kernel-free geometry | `solidcore/crates/cad-geom/src/cleat_layout.rs` | Connection frame `F`, cleat placement planes, cleat length, symmetrical rows, support gauge, 3D extents, hole centres on both legs, root-fillet clearances, 3D bolt clash, wrench clearance. Pure `f64` and `cad-values` types; returns `None` on degenerate input, never panics. |
| Feature choices & checks | `crates/feature-frames/src/web_cleat.rs` | Bounds and hostile-input validation (`Refused`), support-kind checks, optional detailing limits, human-readable findings. Calls `cad_geom::cleat_layout` for all geometry; performs no vector maths or coordinate arithmetic (`cargo xtask app-geometry`). |
| Document & evaluation (stage 2) | `crates/doc/src/web_cleat.rs` | `FeatureKind::FrameWebCleat`, persistent picks, body generation and hole cuts through `kernel-api`. |
| Commands (stage 2) | `crates/engine/src/cmd/frame_web_cleat.rs` | `frame.web_cleat` and read-only `frame.web_cleat.check`, JSON schemas. |
| Dialog (stage 3) | `crates/ui-egui/src/dialogs_web_cleat.rs` | UI-kit dialog, live preview, findings list, original command icon. |
| Shared rules (stage 4) | `crates/doc/src/joint_rules.rs` (#31890) | Populates `FabricationLimits` and hole clearances from shared Frame structures rules (`EN 1993-1-8:2005` Table 3.3, `EN 1090-2:2018` Table 11). Never duplicated here. |

Stage 1 touches none of the Endplate (`end_plate*.rs`), Joint Plate (`plate_layout*.rs`,
`joint_plate*.rs`), Gusset (`gusset*.rs`) or Mounting Plate (`frame_plate*.rs`) files.

## 7. Build stages

1. **Stage 1 (this PR):** design page (`docs/design/web-cleats.md`), pure geometry
   (`cad_geom::cleat_layout`) and feature layout/checks (`solidcraft_feature_frames::web_cleat`)
   with unit tests. No document feature or command yet.
2. **Stage 2:** `frame.web_cleat` feature and read-only `frame.web_cleat.check` command: build
   the cleat angle body (or pair), cut holes through the cleats, beam web and support, and trim
   the beam end for the erection gap using entered dimensions (no rule set). Start with one
   connection per feature while keeping the stored shape open to a reusable cleat type/mark
   later, without forcing Endplate's exact structure.
3. **Stage 3:** interactive dialog built with the UI kit, original command icon, and UI text
   in `assets/locales/pending/`.
4. **Stage 4:** wire shared Frame structures fabrication rules (`EN 1993-1-8:2005` Table 3.3,
   `EN 1090-2:2018` Table 11) from #31890 / `crates/doc/src/joint_rules.rs` into web cleats
   without duplicating any standard table.

## 8. Worked analytic reference case (WC-A)

Beam: `IPE 300` (`t_w = 7.1`, `b = 150`, `d = 248.6`). Support: `HEB 300` flange (`t_f = 19`,
`b = 300`, `t_w = 11`, `r1 = 27`, web straight depth `d = 208`). Cleats: pair of `RSA 90x90x10`
(`leg = 90`, `t = 10`, `r1 = 11`). Bolts: M20 (`d0 = 22`, `web_bolt_radius = 18.5` from
`ISO 7089` washer `d2 / 2`, `sup_bolt_radius = 30 / sqrt(3) ≈ 17.321` for the hex head inside
the cleat corner, `sup_bolt_back_radius = 18.5` for the `ISO 7089` washer and nut on the far
side of the support, `web_bolt_protrusion = 27.9`, `sup_bolt_protrusion = 12.5`,
`socket_radius = 21.0`). Layout: `n_rows = 3`, `pitch = 60`, `e1 = 35`, `g_web = 55`,
`g_sup = 55`, `gap = 10`.

| Quantity | Value (mm) |
|---|---|
| Cleat length `L` | `2 * 60 + 2 * 35 = 190.0` (`<= 248.6`) |
| Row heights `z` | `+60.0, 0.0, -60.0` |
| Support gauge `w` | `7.1 + 2 * 55 = 117.1` (`y = ±58.55`) |
| Web / support grips | `27.1` / `29.0` |
| Pair bounding box in `F` | `x in [0, 90]`, `y in [-93.55, +93.55]`, `z in [-95, +95]` |
| Beam web end distance | `55 - 10 = 45.0` |
| Support flange edge distance | `(300 - 117.1) / 2 = 91.45` |
| Support flange root-fillet threshold (`HEB 300` flange) | `2 * (5.5 + 27 + 18.5) = 102.0` (`w = 117.1 >= 102.0`, clear) |
| Support web bolt-fit limit (`HEB 300` web) | `208 - 2 * 18.5 = 171.0` (`w = 117.1 <= 171.0`, clear) |
| Root-fillet clearances (web / support) | `+15.5` / `+16.679` |
| 3D bolt clash clearances (`x` / `y` / `z`) | `+14.0` / `-0.221` / `-35.821` (no clash) |
| Wrench clearances (web / support) | `+11.5` / `+13.0` (clear) |
| Findings | 0 errors, 0 warnings |
