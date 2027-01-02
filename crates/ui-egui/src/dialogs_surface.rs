//! Dialogs for the surface tools and face splitting (#19): Surface Extrude, Revolve, Sweep and
//! Loft, Offset and Ruled Surface, Blend and Boundary Surface, Patch, Stitch, Thicken, Extend, Trim, Untrim,
//! Fair Surface, Match Surface and Split Face. Each has a live preview and Edit Feature.

use crate::dialogs::put;
use crate::dialogs::tool_body::{ToolBody, render};
use crate::tool_form::{Field, Numeric};

pub(crate) use cad_values::Vec3;
use serde_json::{Map, Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::doc::{
    AxisRef, ChamferReference, Direction, ExtendTo, FaceAt, FeatureKind, Mat, PlaneRef, Position, ProfileSel, RuledCorners, RuledMode,
    SurfaceFilletType,
};
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::kernel::{Builds as _, Construction, Continuity};
use solidcraft_ui_intent::continuity::{self, Levels};

use crate::SolveApp;
use crate::dialogs::{FROM_OBJECT, Kind, OPS, object_on, object_point, op_index};
use crate::loft_sections::SurfaceSection;
use crate::selection::{
    AXES, BODIES, CURVES, EDGES, FACES, PLANES, POINTS, PROFILES, SKETCH_LINES, SNAP_POINTS, SelInput, SelectionExt as _, VERTICES, items,
    point_value as pt,
};

crate::dialog_descriptor::dialog_descriptors! {
    /// A surface tool dialog's values.
    #[derive(Clone, Debug, PartialEq)]
    pub enum Surf {
        Offset("surface.offset", "OFFSET SURFACE", [("Faces", FACES, true)],
            FeatureKind::SurfaceOffset { distance, chain, corners, tolerance, .. }) {
            distance: String = "2 mm".into() => distance.to_string(),
            chain: bool = false => *chain,
            // Saved before the choice (#32027): each face moves on its own.
            apart: bool = false => corners.is_none_or(|c| c == solidcraft_engine::kernel::OffsetCorners::Apart),
            tolerance: String = String::new() => tolerance.as_ref().map(ToString::to_string).unwrap_or_default(),
            // Open Advanced, which holds the tolerance, once when it is next drawn (one is in use).
            show_advanced: bool = false => tolerance.is_some(),
        } => json!({"distance": distance, "corners": if *apart { "apart" } else { "extended" }});
        Stitch("surface.stitch", "STITCH", [("Surfaces", crate::selection::BODY_OR_FEATURE, true)],
            FeatureKind::Stitch { tolerance, allow_open, stays_surface, .. }) {
            tolerance: String = String::new() => if tolerance.trim() == "0" { String::new() } else { tolerance.to_string() },
            allow_open: bool = false => *allow_open,
            stays_surface: bool = false => *stays_surface,
        } => json!({"allow_open": allow_open, "stays_surface": stays_surface});
        Thicken("surface.thicken", "THICKEN", [("Surfaces", crate::selection::BODY_OR_FEATURE, true)],
            FeatureKind::Thicken { thickness, symmetric, operation, .. }) {
            thickness: String = "2 mm".into() => thickness.to_string(),
            symmetric: bool = false => *symmetric,
            operation: usize = 0 => op_index(operation),
        } => json!({"thickness": thickness, "symmetric": symmetric, "operation": OPS.get(*operation).copied().unwrap_or("new")});
        // `to_object`: the edges go up to the plane, face or body in the To Object input, not a
        // distance; `each_other`: the end edges of two faces at a corner are extended at each
        // other (Each Other, #31078), no distance either; `bounds`: the face goes back to its
        // surface's own bounds (Back to Bounds), with no distance, Type or Continuity to choose.
        // `mode`: how the surface goes on past its edges: 0 natural (the default, not sent), 1
        // tangent (G1, flat), 2 curvature (G2), as the Continuity row shows them, 3 a law
        // extension (Type: Angle), which leaves the edges at `angle` to the surface (#22415), or 4
        // a perpendicular one (Type: Perpendicular): a law extension at a right angle, toward the
        // side the face's normal points to, or the other side with `flip`. The angle is sent with
        // a law extension only: the command refuses it with any other mode. An extent that can't
        // take the mode chosen for another one sends natural ([`extend_sent_mode`]).
        // `level`: the Continuity row's choice while `mode` holds a strip's Type (3 or 4), so that
        // neither row changes the other's: Each Other shows and sends it, and Continue takes it back.
        // `extend_target`: up to a whole surface body, that body grows to meet the extension too
        // (Extend the target too, [`extend_options`]); sent with a whole body only (`commands`).
        // `by_direction`: Type Angle set by a fixed direction (Set by: Direction, #34043), picked in
        // its own input or kept from the feature (`commands` sends it), not by `angle`;
        // `direction_flip` turns it round. `round`: the strips' outside corners are rounded, not
        // mitred, at an angle only: along one direction the strips meet at every corner. `face_left`:
        // the edges picked left the saved face to measure from, which is back once they suit it again.
        Extend("surface.extend", "EXTEND", [("Edges", EDGES, true)],
            FeatureKind::SurfaceExtend { distance, up_to, mode, angle, corners, direction, extend_target, .. }) {
            distance: String = "10 mm".into() => distance.to_string(),
            to_object: bool = false => matches!(up_to, Some(ExtendTo::Plane(_) | ExtendTo::Face(_) | ExtendTo::Body(_))),
            each_other: bool = false => matches!(up_to, Some(ExtendTo::EachOther)),
            bounds: bool = false => matches!(up_to, Some(ExtendTo::Bounds)),
            mode: usize = 0 => extend_mode_index(*mode, angle.as_ref().map(ToString::to_string).as_deref()),
            level: usize = 0 => 0,
            angle: String = EXTEND_ANGLE.into() => angle.as_ref().map_or_else(|| EXTEND_ANGLE.to_string(), ToString::to_string),
            flip: bool = false => angle.as_ref().is_some_and(|a| a.to_string().trim() == EXTEND_RIGHT_ANGLES[1]),
            extend_target: bool = false => *extend_target,
            by_direction: bool = false => direction.is_some() && angle.is_none(),
            direction_flip: bool = false => false,
            round: bool = false => *corners == RuledCorners::Round,
            face_left: bool = false => false,
        } => {
            let mut p = if *to_object || *each_other || *bounds { json!({}) } else { json!({"distance": distance}) };
            let mode = extend_sent_mode(*mode, *level, *each_other, *bounds);
            if let Some(word) = EXTEND_MODES.get(mode).filter(|_| mode > 0) {
                p["mode"] = json!(word);
            }
            let along = extend_along(mode, *by_direction);
            if mode == EXTEND_LAW && !along {
                p["angle"] = json!(angle);
            } else if mode == EXTEND_PERPENDICULAR {
                p["mode"] = json!("law");
                p["angle"] = json!(EXTEND_RIGHT_ANGLES[usize::from(*flip)]);
            }
            if mode >= EXTEND_LAW && !along && *round {
                p["corners"] = json!("round");
            }
            p
        };
        Fair("surface.fair", "ui.fair_surface_title", [("Surface or faces", BODIES | FACES, true)],
            FeatureKind::SurfaceFair { strength, iterations, keep_edges, tolerance, .. }) {
            strength: f64 = 1.0 => *strength,
            iterations: u32 = 1 => *iterations,
            keep_edges: bool = true => *keep_edges,
            tolerance: String = String::new() => tolerance.to_string(),
        } => json!({"strength": strength, "iterations": iterations, "keep_edges": keep_edges});
        Match("surface.match", "ui.match_surface_title", [("Surface or face", BODIES | FACES, true), ("Target", BODIES | FACES, false), ("Target edges", EDGES, true)],
            FeatureKind::SurfaceMatch { order, .. }) {
            order: Continuity = Continuity::G2 => *order,
            mirror: Option<crate::mirror_edges::Side> = None => None,
        } => json!({"order": order.as_str()});
        Morph("surface.morph", "ui.morph_surface_title", [("Surface or faces", BODIES | FACES, true), ("ui.morph_base_surface", BODIES | FACES, false), ("ui.morph_target_surface", BODIES | FACES, false)],
            FeatureKind::SurfaceMorph { map_mode, scale, tolerance, flip_u, flip_v, swap_uv, keep_original, .. }) {
            map_mode: usize = 0 => usize::from(matches!(map_mode, solidcraft_engine::doc::MorphMapMode::Translate)),
            scale: String = "1".into() => scale.to_string(),
            tolerance: String = "0.01 mm".into() => tolerance.to_string(),
            flip_u: bool = false => *flip_u,
            flip_v: bool = false => *flip_v,
            swap_uv: bool = false => *swap_uv,
            keep_original: bool = false => *keep_original,
        } => json!({
            "map_mode": if *map_mode == 1 { "translate" } else { "normal_to_normal" },
            "flip_u": flip_u,
            "flip_v": flip_v,
            "swap_uv": swap_uv,
            "keep_original": keep_original,
        });
        // The two faces are picked, each where its surface is kept (#24974): the command takes a
        // point on each, which also says which side of the other surface stays. An optional hold
        // line (#30367), sketch curves on the first surface, takes the radius's place.
        Fillet("surface.fillet", "cmd.surface_fillet", [("ui.surface_fillet_first", FACES, false), ("ui.surface_fillet_second", FACES, false), ("ui.surface_fillet_hold_line", CURVES, true)],
            FeatureKind::SurfaceFillet { radius, trim, extend, section, .. }) {
            radius: String = "2 mm".into() => radius.to_string(),
            trim: usize = 0 => trim_index(trim),
            extend: bool = false => *extend,
            ftype: usize = 0 => SURFACE_FILLET_TYPES.iter().position(|(_, t)| t == section).unwrap_or(0),
        } => {
            let mut p = json!({"radius": radius, "extend": extend});
            if let Some((_, t)) = SURFACE_FILLET_TYPES.get(*ftype).filter(|_| *ftype > 0) {
                p["type"] = json!(surface_fillet_type_word(*t));
            }
            trim_params(p, *trim)
        };
        // `ctype`: an index into [`crate::dialogs::CHAMFER_TYPES`]; `distance2` and `angle` are
        // sent for their type only.
        Chamfer("surface.chamfer", "cmd.surface_chamfer", [("ui.surface_fillet_first", FACES, false), ("ui.surface_fillet_second", FACES, false)],
            FeatureKind::SurfaceChamfer { distance, distance2, angle, reference, flip, trim, extend, .. }) {
            distance: String = "2 mm".into() => distance.to_string(),
            ctype: usize = 0 => if distance2.is_some() { 1 } else { usize::from(angle.is_some()) * 2 },
            distance2: String = "2 mm".into() => distance2.as_ref().map_or_else(|| "2 mm".into(), |d| d.to_string()),
            angle: String = "45 deg".into() => angle.as_ref().map_or_else(|| "45 deg".into(), |a| a.to_string()),
            reference: usize = 0 => CHAMFER_REFERENCES.iter().position(|(_, _, r)| r == reference).unwrap_or(0),
            flip: bool = false => *flip,
            trim: usize = 0 => trim_index(trim),
            extend: bool = false => *extend,
        } => {
            let mut p = json!({"distance": distance, "extend": extend});
            match *ctype {
                1 => p["distance2"] = json!(distance2),
                2 => p["angle"] = json!(angle),
                _ => {}
            }
            if *ctype > 0 {
                p["flip"] = json!(flip);
                if let Some((_, word, _)) = CHAMFER_REFERENCES.get(*reference).filter(|_| *reference > 0) {
                    p["reference"] = json!(word);
                }
            }
            trim_params(p, *trim)
        };
        ; custom {
            /// `start`: the Start offset from the sketch plane (empty: none), shown while
            /// `offset_start` (Start is Offset).
            /// `direction`: an index into [`EXTRUDE_SIDES`]; `to_object`: the extent is To Object
            /// (the To Object input holds the pick), with `to_offset` past it (empty: none);
            /// `to_next`: the extent is To Next (each wall runs on until it meets a body).
            /// `taper`: the angle the walls lean by, as typed, sent while it is not zero or the
            /// feature has one (`taper_present`: an authored zero taper is still a parameter).
            Extrude {
                distance: String,
                direction: usize,
                to_object: bool,
                to_next: bool,
                to_offset: String,
                taper: String,
                taper_present: bool,
                start: String,
                offset_start: bool,
            },
            /// `axis`: a stored {origin, dir} axis, used while no axis is picked.
            Revolve {
                angle: String,
                symmetric: bool,
                axis: Option<Value>,
            },
            Sweep(crate::dialogs_sweep::SweepOpts),
            /// A curve at a distance along a face, into the sketch being edited (#22414).
            OffsetCurve(crate::dialogs_offset_curve::OffsetCurveOpts),
            /// A helix wound on a cylindrical or conical face, into the sketch being edited.
            Helix(crate::dialogs_helix::HelixOpts),
            /// The solid's proposed wall pairs, the limit and the options (#11439).
            Midsurface(crate::dialogs_midsurface::MidOpts),
            /// `rail_fit`: how the guide rails reshape the sections (an index into the sweep dialog's
            /// rail fits).
            Loft {
                rail_fit: usize,
                rail_type: usize,
                merge_tangent: bool,
                /// How smoothly each end meets its section's extrusion or the face beside its
                /// edges (#20545), [first, last].
                continuity: [Continuity; 2],
                crown: [f64; 2],
                adapt_guide: bool,
                guide_alignment: Option<[bool; 2]>,
                /// The two sections, counted from 0, the loft is kept between (#36116); `None`
                /// keeps the whole loft.
                keep_between: Option<[usize; 2]>,
                /// The edited loft's sections that are more than one picked profile.
                stored: Vec<StoredSection>,
            },
            /// `continuity`: each end's, [from, to]; `bulge`: how
            /// full each end leaves (0 is the plain bridge); `stitch`: sew the blend onto both bodies.
            Blend {
                continuity: [Continuity; 2],
                bulge: [f64; 2],
                stitch: bool,
            },
            /// `continuity`: for a loop of sketch curves, how much of
            /// the sketch's plane each side repeats; for picked edges, how the surface meets the faces
            /// beside them); `crown`: how full the middle of a loop of sketch curves is (0: the plain
            /// surface); `join`: sew the surface into the body of its edges; `curves`: what the
            /// list of a network's curves set for a curve on a body's edges (#24168).
            Boundary {
                continuity: Continuity,
                crown: f64,
                join: bool,
                curves: Vec<crate::boundary_curves::CurveSetting>,
                /// The network's curves that lie in a mirror plane (#40202).
                mirrors: Vec<crate::mirror_edges::Mirrored>,
            },
            /// `continuity`: how a patch on edges meets the faces
            /// beside its loop); `crown`: how full its middle is (0: the plain patch);
            /// `edges`: the edges of the loop that meet theirs with a continuity
            /// of their own; `loops`: the 3D loops of the patch being edited, each with its sketch and
            /// the curves that stand for it among the picks (`patch_3d_loops`); `lost`: its sketch and the
            /// picks it opened with, when the sketch no longer has one of those loops.
            Patch {
                continuity: Continuity,
                crown: f64,
                edges: Vec<PatchEdge>,
                /// The loop's edges that lie in a mirror plane (#40202).
                mirrors: Vec<crate::mirror_edges::Mirrored>,
                loops: Vec<(u64, usize, Vec<String>)>,
                lost: Option<(u64, Vec<Sel>)>,
            },
            RefinedWeld,
            Unstitch,
            ReverseNormal,
            /// `mode`: an index into [`RULED_MODES`].
            Ruled {
                distance: String,
                mode: usize,
                angle: String,
                flip: bool,
                round: bool,
            },
            /// `direction`: the stored sweep direction of trimming curves (none: the sketch's normal).
            /// `face_normal`: the stored choice to project them along the surface's normal instead.
            Trim {
                extend: bool,
                stitch: bool,
                direction: Option<Vec3>,
                face_normal: bool,
            },
            /// `holes`: an index into [`UNTRIM_HOLES`].
            /// `full`: the feature's full outer boundary (`outer: "full"`), kept through an edit and
            /// sent only while `outer` is on ([`untrim_rows`]).
            /// `kept`: the feature's faces as Edit Feature shows them, to send each back as it was
            /// saved while it stays picked.
            Untrim {
                holes: usize,
                outer: bool,
                in_place: bool,
                full: bool,
                kept: Vec<UntrimKept>,
            },
            /// `direction`: the stored sweep direction of the sketch's curves, one no pick stands
            /// for (Edit Feature); `keep_direction`: it is used while no direction is picked
            /// (unticked: the default, the sketch's normal or the faces' normal at each 3D curve).
            SplitFace {
                direction: Option<Vec3>,
                keep_direction: bool,
            },
        }
    }
}

impl Surf {
    pub fn title(&self) -> &'static str {
        match self {
            Surf::Extrude { .. } => "SURFACE EXTRUDE",
            Surf::Revolve { .. } => "SURFACE REVOLVE",
            Surf::Sweep(_) => "SURFACE SWEEP",
            Surf::OffsetCurve(_) => "OFFSET CURVE",
            Surf::Helix(_) => "cmd.sketch.helix",
            Surf::Midsurface(_) => "MIDSURFACE",
            Surf::Loft { .. } => "SURFACE LOFT",
            Surf::Blend { .. } => "BLEND SURFACE",
            Surf::Boundary { .. } => "BOUNDARY SURFACE",
            Surf::Patch { .. } => "PATCH",
            Surf::RefinedWeld => "cmd.form.refined_weld",
            Surf::Unstitch => "UNSTITCH",
            Surf::ReverseNormal => "REVERSE NORMAL",
            Surf::Ruled { .. } => "RULED SURFACE",
            Surf::Trim { .. } => "TRIM",
            Surf::Untrim { .. } => "UNTRIM",
            Surf::SplitFace { .. } => "SPLIT FACE",
            _ => self.simple_metadata().map_or("", |(_, title)| title),
        }
    }

    /// The value on the canvas.
    pub fn primary(&mut self) -> Option<(&'static str, ValueKind, &mut String)> {
        Some(match self {
            Surf::Thicken { thickness, .. } => ("Thickness", ValueKind::Length, thickness),
            // Extending to an object, two faces at each other, or back to the surface's bounds has
            // no distance to drag.
            Surf::Extend { to_object: true, .. } | Surf::Extend { each_other: true, .. } | Surf::Extend { bounds: true, .. } => return None,
            Surf::Extrude { to_object: true, to_offset, .. } => ("To Offset", ValueKind::Length, to_offset),
            // To Next has no length to type or drag: the bodies in the way end the walls.
            Surf::Extrude { to_next: true, .. } => return None,
            Surf::Extend { distance, .. } | Surf::Extrude { distance, .. } | Surf::Offset { distance, .. } | Surf::Ruled { distance, .. } => {
                ("Distance", ValueKind::Length, distance)
            }
            Surf::Revolve { angle, .. } => ("Angle", ValueKind::Angle, angle),
            Surf::OffsetCurve(o) => ("Distance", ValueKind::Length, &mut o.distance),
            _ => return None,
        })
    }
}

/// The levels `allowed` offers, for the shared continuity picker (`allowed` is a construction's
/// run of orders, `Construction::offered`).
pub(crate) fn levels(allowed: &[Continuity]) -> Levels {
    let order = |g: Option<&Continuity>| g.map_or(Continuity::G1.order(), |g| g.order());
    Levels::new(order(allowed.first()), order(allowed.last()))
}

/// The levels the active kernel builds for `by` (`Construction::offered`), for the shared
/// continuity picker, keeping `saved`: a saved level it does not build stays shown and kept, never
/// lowered, as in [`continuity_row`].
pub(crate) fn offered_keeping(by: Construction, saved: Option<usize>) -> Levels {
    let offered = levels(&by.offered());
    match saved {
        Some(saved) if !offered.contains(saved) => Levels::new(offered.lowest().min(saved), offered.highest().max(saved)),
        _ => offered,
    }
}

/// The continuity picker's hover text in the user's language: a line per level, then `note`.
pub(crate) fn continuity_help(levels: Levels, note: Option<&str>) -> String {
    levels.help(|id| solidcraft_ui_text::tr_by_id(id).to_string(), note)
}

/// The one control that chooses a continuity order, wherever one is chosen: the shared
/// continuity picker (`solidcraft_ui_intent::continuity`, also `ui_kit::continuity`) over
/// `allowed` (what the construction builds, `Construction::offered`). Its labels name the order
/// and its code, "Curvature (G2)", and its hover text has a line per order. A saved value not in
/// `allowed` (one the active kernel does not build) stays shown and kept. Tokens: `row, dropdown`.
pub(crate) fn continuity_row(host: &mut impl ToolBody, label: &str, id: &str, value: &mut Continuity, allowed: &[Continuity]) {
    continuity_row_noted(host, label, id, value, allowed, None)
}

/// A loft's two continuity rows, its first section's and its last's (#20545), over what the
/// active kernel builds for a loft's ends (`Construction::LoftEnds`). A saved level outside them
/// stays shown and kept ([`continuity_row`]). `id` prefixes the rows' ids; `note` is the
/// dialog's own line under the orders' hover lines ([`continuity_row_noted`]).
pub(crate) fn loft_continuity_rows(host: &mut impl ToolBody, id: &str, continuity: &mut [Continuity; 2], note: Option<&str>) {
    let [first, last] = continuity;
    let offered = Construction::LoftEnds.offered();
    continuity_row_noted(host, "Start continuity", &format!("{id}_cont0"), first, &offered, note);
    continuity_row_noted(host, "End continuity", &format!("{id}_cont1"), last, &offered, note);
}

/// The Surface Loft's "keep part between sections" rows (#36116): a toggle, and while it is on the
/// two sections, counted from 1 for the user and stored from 0. `picks`, the section picks, bounds
/// the steppers (each section is at least one pick); the command checks the real section count.
pub(crate) fn loft_keep_rows(host: &mut impl ToolBody, keep_between: &mut Option<[usize; 2]>, picks: usize) -> bool {
    let mut on = keep_between.is_some();
    render(
        host,
        [Field::toggle("sl_keep_between", "ui.surface_loft_keep_between", &mut on)
            .with_help(solidcraft_ui_text::tr_by_id("ui.surface_loft_keep_between_tip"))],
    );
    match (on, *keep_between) {
        (false, _) => {
            *keep_between = None;
            false
        }
        (true, keep) => {
            let [first, second] = keep.unwrap_or([0, 1]);
            let top = u32::try_from(picks.max(second + 1).max(2)).unwrap_or(u32::MAX);
            let mut from = u32::try_from(first + 1).unwrap_or(1);
            let mut to = u32::try_from(second + 1).unwrap_or(2);
            let mut enter =
                render(host, [Field::numeric("sl_keep_from", Numeric::Unsigned("ui.surface_loft_keep_from", &mut from, 1..=top, 1.0, ""))]);
            enter |= render(host, [Field::numeric("sl_keep_to", Numeric::Unsigned("ui.surface_loft_keep_to", &mut to, 1..=top, 1.0, ""))]);
            let index = |n: u32| usize::try_from(n.max(1) - 1).unwrap_or_default();
            *keep_between = Some([index(from), index(to)]);
            enter
        }
    }
}

/// A Fullness row, the commands' `crown`: 0 is the plain surface, more is fuller, less is flatter.
/// Whether Enter was pressed in it.
fn fullness_row(host: &mut impl ToolBody, id: &str, label: &str, value: &mut f64, help: &str) -> bool {
    render(host, [Field::numeric(id, Numeric::Number(label, value, -0.9..=3.0, 0.01, "")).with_help(help)])
}

/// [`continuity_row`] with a feature's own line under the orders' hover lines (what a patch does
/// at a corner).
pub(crate) fn continuity_row_noted(
    host: &mut impl ToolBody,
    label: &str,
    id: &str,
    value: &mut Continuity,
    allowed: &[Continuity],
    note: Option<&str>,
) {
    let levels = levels(allowed);
    let help = continuity_help(levels, note);
    let saved = value.order();
    if levels.contains(saved) {
        let mut level = saved;
        continuity::field(id, label, &mut level, levels, &help, |field| render(host, [field]));
        if let Some(chosen) = Continuity::from_order(level) {
            *value = chosen;
        }
        return;
    }
    // A saved level the active kernel does not offer stays shown and kept, never lowered: the
    // router hands it to solidcore (counted) or refuses it, naming the kernel.
    let mut options: Vec<usize> = levels.iter().collect();
    options.push(saved);
    options.sort_unstable();
    let labels: Vec<&str> = options.iter().map(|level| continuity::label(*level)).collect();
    let mut index = options.iter().position(|level| *level == saved).unwrap_or_default();
    render(host, [Field::choice(id, label, &mut index, &labels).with_help(&help)]);
    if let Some(chosen) = options.get(index).copied().and_then(Continuity::from_order) {
        *value = chosen;
    }
}

/// A patch edge with a continuity of its own, kept on its pick: the body and the point it was
/// picked at, which is also where the command finds the edge (`{edge, g}`).
#[derive(Clone, Debug, PartialEq)]
pub struct PatchEdge {
    pub body: String,
    pub point: Vec3,
    pub g: Continuity,
}

/// A face of an edited Untrim. The dialog shows it on its body, where that is shown now; the
/// feature keeps the point it was picked at, and in which frame, and a later move of a part takes
/// the two apart. While the pick stays as it is shown, the command gets the saved one back.
#[derive(Clone, Debug, PartialEq)]
pub struct UntrimKept {
    /// The pick as the Face box holds it.
    body: String,
    shown: Vec3,
    /// The feature untrims the face where it is, not a copy: what the pick stands for.
    on_body: bool,
    /// The saved point as the command takes it.
    saved: Vec3,
    /// Takes a hole's point from where the body is shown to where the command takes it with `saved`.
    holes: Mat,
}

/// A Surface Loft section as the edited feature stores it, where its picks alone would not send it
/// back as it was (#36436): a whole sketch, every profile of one, or several profiles as one section.
#[derive(Clone, Debug, PartialEq)]
pub struct StoredSection {
    pub(crate) sketch: u64,
    /// The profiles the Sections field shows for it, one pick after another.
    pub(crate) picks: Vec<usize>,
    /// The section as `surface.loft` takes it.
    section: Value,
}

impl StoredSection {
    fn of(app: &SolveApp, sec: &solidcraft_engine::doc::SheetSection) -> Option<Self> {
        if sec.body.is_some() || !sec.curves.is_empty() {
            return None;
        }
        let sketch = sec.sketch.0;
        let st = crate::open_meshing::session_world(&app.session);
        let picks = crate::dialogs::profile_indices(st.sketch(sketch)?, sec.profiles.as_ref().unwrap_or(&ProfileSel::All));
        let section = match &sec.profiles {
            None => json!({"sketch": sketch}),
            Some(ProfileSel::All) => json!({"sketch": sketch, "profiles": "all"}),
            Some(_) if picks.len() > 1 => json!({"sketch": sketch, "profiles": &picks}),
            // One picked profile is sent as it is picked.
            Some(_) => return None,
        };
        (!picks.is_empty()).then_some(Self { sketch, picks, section })
    }

    /// Whether `picks` start with all of this section's own.
    pub(crate) fn starts(&self, picks: &[Sel]) -> bool {
        picks.len() >= self.picks.len()
            && self.picks.iter().zip(picks).all(|(own, x)| matches!(x, Sel::Profile { sketch, index } if *sketch == self.sketch && index == own))
    }
}

/// What each dialog's continuity rows offer: the orders its construction builds, from the
/// kernel's table, so an order a construction learns shows up by itself.
fn patch_orders() -> Vec<Continuity> {
    Construction::Patch.offered()
}

/// The patch's own hover line: what it reaches at a corner whose faces meet each other with
/// different curvatures (tangent only: no surface smooth at the corner has both curvatures there).
fn patch_corner_note() -> String {
    tr!("ui.patch_continuity_corner_tip").to_string()
}

/// Whether `e` is the continuity of pick `x`.
fn patch_edge_holds(e: &PatchEdge, x: &Sel) -> bool {
    matches!(x, Sel::Edge { body, point, .. } if *body == e.body && *point == e.point)
}

/// A patch on a loop of edges: under the Continuity row, a row per edge, named as the list of
/// picks names it, with the same picker. An edge follows the Continuity row until its own row is
/// set to another level; setting it back to the row's level makes it follow again. Shown folded,
/// as most patches meet every edge alike.
fn patch_edge_rows(
    host: &mut impl ToolBody,
    all: Continuity,
    own: &mut Vec<PatchEdge>,
    mirrors: &mut Vec<crate::mirror_edges::Mirrored>,
    picks: &[Sel],
) {
    let edges: Vec<(&String, usize, Vec3, &Sel)> =
        picks.iter().filter_map(|x| if let Sel::Edge { body, index, point } = x { Some((body, *index, *point, x)) } else { None }).collect();
    // What is not on a picked edge goes, so a row never stands for an edge that is not there.
    own.retain(|e| picks.iter().any(|x| patch_edge_holds(e, x)));
    // Only a loop of edges takes a continuity per edge.
    if edges.len() < 2 || edges.len() != picks.len() {
        return;
    }
    let orders = patch_orders();
    let levels = levels(&orders);
    let help = crate::mirror_edges::help(levels, None);
    let labels: Vec<&str> = levels.labels().iter().copied().chain([crate::mirror_edges::MIRROR_PLANE]).collect();
    let mirror = levels.labels().len();
    let rows: Vec<(String, String)> =
        edges.iter().enumerate().map(|(n, (body, index, ..))| (format!("pa_cont_edge_{n}"), format!("{body} · edge {index}"))).collect();
    let before: Vec<usize> = edges
        .iter()
        .map(|(body, _, point, x)| {
            if crate::mirror_edges::of(mirrors, 0, &[x]).is_some() {
                return mirror;
            }
            let g = own.iter().find(|e| e.body == **body && e.point == *point).map_or(all, |e| e.g);
            levels.index(g.order())
        })
        .collect();
    let mut chosen = before.clone();
    let children: Vec<Field> =
        rows.iter().zip(chosen.iter_mut()).map(|((id, label), index)| Field::choice(id, label, index, &labels).with_help(&help)).collect();
    render(host, [Field::section("pa_edges", "ui.patch_edge_continuity", false, children)]);
    for ((body, _, point, x), (now, was)) in edges.iter().zip(chosen.iter().zip(&before)) {
        if now == was {
            continue;
        }
        let side = (*now == mirror).then(|| (String::new(), crate::mirror_edges::Side::default()));
        let mirrored = side.is_some();
        crate::mirror_edges::set(mirrors, 0, &[x], side);
        own.retain(|e| !(e.body == **body && e.point == *point));
        if mirrored {
            continue;
        }
        let Some(g) = Continuity::from_order(levels.at(*now)) else { continue };
        if g != all {
            own.push(PatchEdge { body: (*body).clone(), point: *point, g });
        }
    }
}

/// What an edited Patch or Boundary Surface keeps in the dialog's `extra` because its rows cannot
/// show it, where that decides Fullness: it is sent in place of what the rows say.
#[derive(Clone, Debug, Default)]
pub(crate) struct KeptShape {
    /// Points to pass through are kept.
    points: bool,
    /// Continuities are kept: whether one of the sides is Tangent or higher.
    smooth: Option<bool>,
}

impl KeptShape {
    /// What `extra` keeps for a surface on `sides` picks.
    pub(crate) fn of(extra: &Map<String, Value>, sides: usize) -> KeptShape {
        let smooth = |g: Continuity| g != Continuity::G0;
        let of_kept = |kept: &Value| {
            // A boundary's are a list, one for each side; a patch's one for all, and edges with their own.
            if let Ok(orders) = serde_json::from_value::<Vec<Continuity>>(kept.clone()) {
                return Some(orders.into_iter().any(smooth));
            }
            let kept: solidcraft_engine::doc::PatchContinuity = serde_json::from_value(kept.clone()).ok()?;
            Some(kept.edges.iter().any(|e| smooth(e.g)) || smooth(kept.all) && kept.edges.len() < sides)
        };
        KeptShape {
            points: extra.get("points").and_then(Value::as_array).is_some_and(|points| !points.is_empty()),
            smooth: extra.get("continuity").and_then(of_kept),
        }
    }
}

/// Whether Fullness shapes a patch on `picks`: one on a loop of a body's edges (a sketch's profiles
/// and loops are filled flat), and with points to pass `through` only where one of its edges is
/// Tangent or higher, as the command takes it.
fn patch_takes_fullness(
    picks: &[Sel],
    through: &[Sel],
    all: Continuity,
    (own, mirrors): (&[PatchEdge], &[crate::mirror_edges::Mirrored]),
    kept: &KeptShape,
) -> bool {
    let mirrored = |x: &Sel| crate::mirror_edges::of(mirrors, 0, &[x]).is_some();
    let order = |x: &Sel| own.iter().find(|e| patch_edge_holds(e, x)).map_or(all, |e| e.g);
    !picks.is_empty()
        && picks.iter().all(|x| matches!(x, Sel::Edge { .. }))
        && (through.is_empty() && !kept.points || kept.smooth.unwrap_or_else(|| picks.iter().any(|x| mirrored(x) || order(x) != Continuity::G0)))
}

fn blend_orders() -> Vec<Continuity> {
    Construction::Bridge.offered()
}

/// What a boundary's Continuity row offers for its curve network.
pub(crate) fn boundary_orders() -> Vec<Continuity> {
    Construction::Network.offered()
}

/// What a boundary's Continuity row offers: the loop patch is a bridge and builds up to
/// Curvature change (G3), a curve network up to Curvature (G2).
fn boundary_form_orders(looped: bool) -> Vec<Continuity> {
    if looped { Construction::Bridge.offered() } else { boundary_orders() }
}

/// What Surface Fillet and Surface Chamfer leave of the two surfaces: both cut back and sewn,
/// only the first, or neither (the round or bevel alone).
const FILLET_TRIMS: [(&str, &str); 3] = [("Both", "both"), ("ui.surface_fillet_trim_first", "first"), ("None", "none")];

/// A saved trim as an index into [`FILLET_TRIMS`].
fn trim_index(trim: &solidcraft_engine::doc::FilletTrim) -> usize {
    use solidcraft_engine::doc::FilletTrim;
    match trim {
        FilletTrim::Both => 0,
        FilletTrim::First => 1,
        FilletTrim::None => 2,
    }
}

/// The surfaces a two-sided Surface Chamfer's first distance can be along (#32436), each with its
/// word in the command.
const CHAMFER_REFERENCES: [(&str, &str, ChamferReference); 3] = [
    ("ui.surface_chamfer_reference_up", "upward", ChamferReference::Upward),
    ("ui.surface_fillet_first", "first", ChamferReference::First),
    ("ui.surface_fillet_second", "second", ChamferReference::Second),
];

/// The cross-sections Surface Fillet's Type row offers, as Fillet names them (#32435).
const SURFACE_FILLET_TYPES: [(&str, SurfaceFilletType); 3] = [
    ("Constant radius", SurfaceFilletType::Constant),
    ("Chord length", SurfaceFilletType::Chord),
    ("ui.fillet_type_curvature", SurfaceFilletType::Curvature),
];

/// The word `surface.fillet`'s `type` takes for `t`.
fn surface_fillet_type_word(t: SurfaceFilletType) -> &'static str {
    match t {
        SurfaceFilletType::Constant => "constant",
        SurfaceFilletType::Chord => "chord",
        SurfaceFilletType::Curvature => "curvature",
    }
}

/// `p` with the trim at `index`; the default (both) is left out, as the feature saves it.
fn trim_params(mut p: Value, index: usize) -> Value {
    if let Some((_, word)) = FILLET_TRIMS.get(index).filter(|_| index > 0) {
        p["trim"] = json!(word);
    }
    p
}

/// Surface Fillet's hold line input: the third, after the two faces.
const FILLET_HOLD: usize = 2;

/// Surface Fillet's hold line as the command takes it, {sketch, curves}, picked as a sweep's guide
/// rail is (a piece in another sketch as {sketch, curve}); none when nothing is picked.
fn hold_line(app: &SolveApp, picks: &[Sel]) -> Result<Option<Value>, String> {
    let mut p = json!({});
    if !crate::dialogs_sweep::rail_params(app, 0, &[picks], &mut p)? {
        return Ok(None);
    }
    Ok(p.get_mut("rails").and_then(Value::as_array_mut).and_then(|rails| rails.pop()))
}

/// One of the two faces of a Surface Fillet or Chamfer as the command takes it: its body and the
/// picked point, which also chooses the side of the other surface that is kept.
fn fillet_face(picks: &[Sel], which: &str) -> Result<Value, String> {
    match picks.first() {
        Some(Sel::Face { body, point, .. }) => Ok(json!({"body": body, "point": pt(*point)})),
        _ => Err(format!("pick a face of the {which} surface, on the side to keep")),
    }
}

/// The rows Surface Fillet and Surface Chamfer share: what is left of the two surfaces, and
/// whether a surface that stops short is extended to meet the other.
fn fillet_trim_rows(host: &mut impl ToolBody, trim: &mut usize, extend: &mut bool) -> bool {
    let enter = render(host, [Field::choice("fillet_trim", "ui.trim", trim, &FILLET_TRIMS.map(|(label, _)| label))]);
    render(host, [Field::section("fillet_options", "Options", true, vec![Field::toggle("extend", "Extend to meet", extend)])]);
    enter
}

/// What a boundary surface becomes: a body of its own, or part of the body of its edges.
const BOUNDARY_OPS: [&str; 2] = ["New Body", "Join"];

/// Which holes Untrim takes away: every one, the picked ones, or none (the outer boundary only).
const UNTRIM_HOLES: [&str; 3] = ["All", "Picked", "None"];

/// How far Extend goes: a distance, up to a picked plane, face or body, two faces' end edges at
/// each other, or back to the surface's own bounds.
const EXTENTS: [&str; 4] = ["ui.distance", "ui.to_object", "ui.extend_each_other", "ui.extend_bounds"];

/// Whether Extend's kept `up_to` (in the window's `extra`) is a plane, face or body the window
/// couldn't pick, which To Object keeps: not a null (one already dropped), nor `bounds` or
/// `each_other`, which are extents of their own.
pub(crate) fn extend_kept_target(v: &Value) -> bool {
    !v.is_null() && v != "bounds" && v != "each_other"
}

/// Whether Extend's Distance drops the kept `up_to` (in the window's `extra`), so the edit clears
/// it from the feature: a plane, face or body the window couldn't pick ([`extend_kept_target`]),
/// or a stored Each Other or Back to Bounds.
pub(crate) fn extend_dropped_by_distance(v: &Value) -> bool {
    !v.is_null()
}

/// The `mode` an extension sends, as the dialog's index: the one its rows show. Each Other only
/// continues the faces, as its Continuity row (`level` beside a strip's Type) says, and Back to
/// Bounds is the surface itself, so a Type or Continuity chosen for another extent waits there,
/// unsent, until that extent is chosen again.
fn extend_sent_mode(mode: usize, level: usize, each_other: bool, bounds: bool) -> usize {
    if bounds {
        0
    } else if each_other && mode >= EXTEND_LAW {
        level
    } else {
        mode
    }
}

/// Whether an extension of `mode` ([`extend_sent_mode`]) runs along a fixed direction: Type Angle,
/// Set by Direction. A Perpendicular one never does.
fn extend_along(mode: usize, by_direction: bool) -> bool {
    mode == EXTEND_LAW && by_direction
}

/// What sets the strip of Type Angle: its angle to the surface, or one fixed direction (#34043).
const EXTEND_SET_BY: [&str; 2] = ["ui.angle", "ui.direction"];

/// Extend's pick input for that direction, labelled as Ruled Surface's.
pub(crate) const EXTEND_DIRECTION: &str = "Direction";

fn extend_direction_input() -> SelInput {
    SelInput::new(EXTEND_DIRECTION, AXES | EDGES, false).tip("ui.extend_direction_tip").follows_control()
}

/// Extend's pick input for the face a strip leaves and its angle is measured from (#35407). It is
/// optional: left empty, the command takes the face beside the most picked edges.
pub(crate) const EXTEND_FROM: &str = "ui.extend_measure_from";

fn extend_from_input() -> SelInput {
    SelInput::new(EXTEND_FROM, FACES, false).tip("ui.extend_measure_from_tip").follows_control()
}

/// Whether a strip off the picked edges has a face to choose: one is picked already, or an edge lies
/// between two faces (a solid's edge, a sheet's seam), so that the strip can leave either.
fn measures_from_a_face(app: &SolveApp, inputs: &[SelInput]) -> bool {
    let picked = inputs.iter().any(|i| i.label == EXTEND_FROM && !i.items.is_empty());
    picked || {
        let st = crate::open_meshing::session_world(&app.session);
        items(inputs, 0).iter().any(|pick| {
            let Sel::Edge { body, index, .. } = pick else { return false };
            st.body(body).is_some_and(|b| b.mesh().edge_faces.get(*index).is_some_and(|faces| faces.iter().any(|f| Some(f) != faces.first())))
        })
    }
}

/// The rows of a strip off the edges (Type Perpendicular or Angle), right under the Type row: Flip,
/// or Set by with the Angle or the Direction; Measure from, with an edge between two faces picked;
/// and Corners, with two edges or more. A saved value a rule would hide shows all the same, so it
/// can be cleared. True when Enter was pressed in a field.
pub(crate) fn extend_strip_rows(
    app: &SolveApp,
    host: &mut impl ToolBody,
    k: &mut Surf,
    inputs: &mut Vec<SelInput>,
    active: &mut usize,
    drafts: &mut crate::dialogs::ModeDrafts,
    extra: &Map<String, Value>,
) -> bool {
    let Surf::Extend { each_other, bounds, mode, level, angle, flip, by_direction, direction_flip, round, face_left, .. } = k else { return false };
    let mode = extend_sent_mode(*mode, *level, *each_other, *bounds);
    let strip = mode >= EXTEND_LAW;
    if mode == EXTEND_LAW {
        let mut by = usize::from(*by_direction);
        render(
            host,
            [Field::choice("sx_by", "ui.extend_set_by", &mut by, &EXTEND_SET_BY).reveals(&[EXTEND_DIRECTION]).with_help(tr!("ui.extend_set_by_tip"))],
        );
        *by_direction = by == 1;
    }
    let along = extend_along(mode, *by_direction);
    let before = inputs.get(*active).map(|i| i.label);
    drafts.pick_as(inputs, active, EXTEND_DIRECTION, extend_direction_input, along);
    // A saved face goes when a chain of the edges has none round it, and is back when each has one
    // again, unless another was picked: edges are picked one by one, and a chain can be joined up
    // last. While no edge is picked it waits.
    let edges = items(inputs, 0);
    let (picked, suits) = (!edges.is_empty(), keeps_reference_face(extra, edges));
    if picked && let Some(from) = inputs.iter_mut().find(|i| i.label == EXTEND_FROM) {
        if !suits && from.items.first().is_some_and(|face| shown_reference_face(extra).as_ref() == Some(face)) {
            from.items.clear();
            *face_left = true;
        } else if !from.items.is_empty() {
            *face_left = false;
        } else if suits && *face_left {
            from.items = shown_reference_face(extra).into_iter().collect();
            *face_left = false;
        }
    }
    // Along a direction the strip takes nothing from the face, so only a face saved with one shows.
    let measured = strip && (saved_face_stands(extra, inputs) || (!along && measures_from_a_face(app, inputs)));
    // An edge picked can bring this box up. It is optional, so the next click stays with the box
    // that had it.
    let was = *active;
    drafts.pick_as(inputs, active, EXTEND_FROM, extend_from_input, measured);
    if measured {
        *active = was;
    }
    // Direction going away hands the next click to the box after it, which can be this one: the
    // edges take it instead.
    if before != Some(EXTEND_FROM) && inputs.get(*active).is_some_and(|i| i.label == EXTEND_FROM) {
        *active = 0;
    }
    // A box that has just gone is not drawn once more at the end of the form.
    if !along {
        host.hide_picks(&[EXTEND_DIRECTION]);
    }
    if !measured {
        host.hide_picks(&[EXTEND_FROM]);
    }
    if !strip {
        return false;
    }
    let set = if along {
        Field::toggle("sx_direction_flip", "Flip", direction_flip)
    } else if mode == EXTEND_PERPENDICULAR {
        Field::toggle("sx_flip", "Flip", flip)
    } else {
        Field::expr("angle", "Angle", angle, "")
    };
    let enter = render(host, [set.reveals(&[EXTEND_FROM])]);
    if !along && (*round || items(inputs, 0).len() > 1) {
        let mut corner = usize::from(*round);
        render(host, [Field::segments("sx_corners", "Corners", &mut corner, &["Mitre", "Round"], &[]).with_help(tr!("ui.extend_corners_tip"))]);
        *round = corner == 1;
    }
    enter
}

/// Extend's Options, the last of its rows. Extend the target too shows with a whole surface body in
/// To Object: a solid's faces can't grow, and a plane or one face has nothing to. Turned on, it
/// stays shown while a body is picked, so it can be turned off.
pub(crate) fn extend_options(app: &SolveApp, host: &mut impl ToolBody, k: &mut Surf, inputs: &[SelInput]) {
    let Surf::Extend { to_object: true, extend_target, .. } = k else { return };
    let Some(Sel::Body { name }) = inputs.iter().find(|i| i.label == EXTEND_TO).and_then(|i| i.items.first()) else { return };
    let solid = crate::open_meshing::session_world(&app.session).body(name).is_some_and(|b| !b.is_surface());
    if solid && !*extend_target {
        return;
    }
    let target = Field::toggle("extend_target", "ui.extend_target_too", extend_target).with_help(tr!("ui.extend_target_too_tip"));
    render(host, [Field::options("extend_options", vec![target])]);
}

/// Extend's `mode` words by the dialog's index: natural, then tangent (G1) and curvature (G2), the
/// Continuity row's levels, then law, which the Type row's Angle chooses. Perpendicular
/// ([`EXTEND_PERPENDICULAR`]) is sent as law at a right angle.
const EXTEND_MODES: [&str; 4] = ["natural", "tangent", "curvature", "law"];
pub(crate) const EXTEND_LAW: usize = 3;
/// The dialog's index for a perpendicular extension: a law extension at a right angle.
pub(crate) const EXTEND_PERPENDICULAR: usize = 4;

/// A perpendicular extension's angle: toward the side the face's normal points to, or (Flip) the
/// other side.
const EXTEND_RIGHT_ANGLES: [&str; 2] = ["90 deg", "-90 deg"];

/// Extend's Type row: the surface goes on (as the Continuity row says), a strip stands square
/// to the surface along the edges, or a strip leaves the edges at an angle (law, #22415).
const EXTEND_TYPES: [&str; 3] = ["ui.extend_continue", "ui.extend_perpendicular", "ui.angle"];

/// A law extension's angle when none is given: tangent to the surface, the command's default.
const EXTEND_ANGLE: &str = "0 deg";

/// The levels an extension offers beside Natural, as the active kernel builds them
/// (`Construction::Extend`): Tangent (G1) and Curvature (G2) in solidcore. `saved` stays shown.
fn extend_levels(saved: Option<usize>) -> Levels {
    offered_keeping(Construction::Extend, saved)
}

/// A stored extension's mode as an index into [`EXTEND_MODES`]: a law extension at the right
/// angle the dialog writes (`angle`) is [`EXTEND_PERPENDICULAR`].
fn extend_mode_index(mode: solidcraft_engine::doc::ExtendMode, angle: Option<&str>) -> usize {
    use solidcraft_engine::doc::ExtendMode;
    match mode {
        ExtendMode::Natural => 0,
        ExtendMode::Tangent => 1,
        ExtendMode::Curvature => 2,
        ExtendMode::Law if angle.is_some_and(|a| EXTEND_RIGHT_ANGLES.contains(&a.trim())) => EXTEND_PERPENDICULAR,
        ExtendMode::Law => EXTEND_LAW,
    }
}

/// Extend's pick input for what the edges go up to: Extrude's To Object label, taking what
/// `surface.extend`'s `up_to` takes.
const EXTEND_TO: &str = "To Object";
const EXTEND_TARGETS: crate::selection::Accept = PLANES | FACES | BODIES;

/// How far a surface extrude goes: a distance, to a picked face or point, or to the first body
/// in the way.
const EXTRUDE_EXTENTS: [&str; 3] = ["Distance", "To Object", "To Next"];

/// The sides To Next offers: an index into [`EXTRUDE_SIDES`] for each (no Symmetric).
const TO_NEXT_SIDES: [usize; 2] = [0, 2];

/// The sides a surface extrude goes to (labels, and the `direction` parameter).
const EXTRUDE_SIDES: [(&str, &str); 3] = [("One Side", "positive"), ("Symmetric", "symmetric"), ("Flipped", "negative")];

/// Whether a surface extrude to the side `direction` (an index into [`EXTRUDE_SIDES`]) takes a
/// taper: One Side and Flipped do, Symmetric does not yet.
fn extrude_tapers(direction: usize) -> bool {
    direction != 1
}

/// The ways a ruled surface leaves its edges (labels, and the `mode` parameter).
const RULED_MODES: [(&str, &str); 4] = [("Normal", "normal"), ("Tangent", "tangent"), ("Angle", "angle"), ("Direction", "direction")];

/// Thicken's box for faces of solids.
pub(crate) const THICKEN_FACES: &str = "Faces";

fn inputs(k: &Surf) -> Vec<SelInput> {
    // The points on the pieces to keep: several on one face count one by one.
    let keep = |label| SelInput { accept: FACES, multi: true, ..SelInput::face_place(label) }.places();
    match k {
        Surf::Extrude { .. } => vec![SelInput::new("Profiles or curves", PROFILES | CURVES, true)],
        Surf::Revolve { .. } => vec![SelInput::new("Profiles or curves", PROFILES | CURVES, true), SelInput::axis("Axis")],
        Surf::Sweep(opts) => {
            let [rail, rail2] = crate::dialogs_sweep::rail_inputs(crate::dialogs_sweep::SWEEP_RAIL_TIP);
            let mut v = vec![
                SelInput::new("Profiles or curves", PROFILES | CURVES | EDGES, true).tip("ui.surface_sweep_profile_tip"),
                SelInput::new("Path", CURVES | EDGES, true).chains(),
                crate::dialogs_sweep::direction_input(),
                rail,
                rail2,
            ];
            v.extend((opts.orientation == crate::dialogs_sweep::SQUARE_TO_FACES).then(crate::dialogs_sweep::faces_input));
            v
        }
        Surf::Loft { .. } => {
            let [rail, rail2] = crate::dialogs_sweep::rail_inputs(crate::dialogs_sweep::SURFACE_LOFT_RAIL_TIP);
            vec![SelInput::new("Sections", PROFILES | CURVES | EDGES, true).chains().tip("ui.surface_loft_sections_tip"), rail, rail2]
        }
        // The align points are optional: one each end leaves towards, for edges whose faces do not
        // say which way that is (#24876).
        Surf::Blend { .. } => vec![
            SelInput::new("From edges", EDGES, true).chains(),
            SelInput::new("To edges", EDGES, true).chains(),
            SelInput::new("Align points", VERTICES | FACES | POINTS, true).places().tip("ui.surface_blend_align_tip"),
        ],
        Surf::Boundary { .. } => {
            vec![SelInput::new("Curves", CURVES | EDGES, true).chains(), SelInput::new("Cross curves", CURVES | EDGES, true).chains()]
        }
        Surf::OffsetCurve(_) => crate::dialogs_offset_curve::inputs(),
        Surf::Helix(_) => crate::dialogs_helix::inputs(),
        Surf::Midsurface(_) => crate::dialogs_midsurface::inputs(),
        Surf::Patch { .. } => {
            vec![
                SelInput::new("Boundary", PROFILES | CURVES | EDGES, true).chains(),
                SelInput::new("Pass through", VERTICES | FACES | SNAP_POINTS, true),
            ]
        }
        // Whole surfaces, and faces of solids in a box of their own (#15322): a click on a surface
        // goes on standing for all of it in the first.
        Surf::Thicken { .. } => vec![
            SelInput::new("Surfaces", crate::selection::BODY_OR_FEATURE, true),
            SelInput::new(THICKEN_FACES, FACES, true).tip("ui.thicken_faces_tip"),
        ],
        Surf::RefinedWeld => vec![SelInput::new("forms.weld.sources", BODIES, true).tip("forms.weld.pick_help")],
        Surf::Unstitch => vec![SelInput::new("ui.unstitch_picks", BODIES | FACES | EDGES, true).tip("ui.unstitch_picks_tip")],
        Surf::ReverseNormal => vec![SelInput::new("Surface, or faces to turn over", BODIES | FACES, true)],
        Surf::Ruled { .. } => {
            vec![SelInput::new("Edges", EDGES, true).chains(), SelInput::new("Reference face", FACES, false), SelInput::direction("Direction")]
        }
        Surf::Trim { .. } => vec![
            SelInput::new("Surface", BODIES, false),
            SelInput::new("ui.trim_tool", BODIES | PLANES | FACES | CURVES, true).tip("ui.trim_tool_tip"),
            keep("Keep (points on it)"),
            SelInput::new("Other surface (mutual trim)", BODIES, false),
            keep("Keep of the other surface"),
        ],
        // Several faces untrim alike in one feature (#34052).
        Surf::Untrim { .. } => vec![SelInput::new("Face", FACES, true), SelInput::new("Holes (edges on them)", EDGES, true)],
        Surf::SplitFace { .. } => vec![
            SelInput::new("Faces to split", FACES, true),
            // A sketch's curves divide the faces, as the command does (#17555), and so do 3D
            // curves, each one picked (#22414). One pick, as before 3D curves: a plane, a face or
            // a planar sketch's curve shows by name and moves on to the next input. Only while
            // its picks are 3D curves of one sketch does it take several ([`sync_split_tool`]).
            SelInput::new("Splitting tool", PLANES | FACES | SKETCH_LINES, false).tip("ui.split_face_tool_tip"),
            // The direction the sketch's curves are swept along (optional).
            SelInput::direction("Direction").tip("ui.split_face_direction_tip"),
        ],
        _ => k.simple_inputs(),
    }
}

/// The dialog for a surface command.
pub fn start(app: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    let k = match id {
        "surface.extrude" => Surf::Extrude {
            distance: crate::dialogs::length_default(&app.session, "10"),
            direction: 0,
            to_object: false,
            to_next: false,
            to_offset: String::new(),
            taper: "0 deg".into(),
            taper_present: false,
            start: String::new(),
            offset_start: false,
        },
        "surface.revolve" => Surf::Revolve { angle: "360 deg".into(), symmetric: false, axis: None },
        "surface.sweep" => Surf::Sweep(crate::dialogs_sweep::SweepOpts::default()),
        "surface.loft" => Surf::Loft {
            rail_fit: 0,
            stored: Vec::new(),
            rail_type: 0,
            merge_tangent: false,
            continuity: [Continuity::G0; 2],
            crown: [0.0; 2],
            adapt_guide: false,
            guide_alignment: None,
            keep_between: None,
        },
        "surface.offset_curve" => {
            Surf::OffsetCurve(crate::dialogs_offset_curve::OffsetCurveOpts::new(crate::dialogs::length_default(&app.session, "5")))
        }
        "sketch.helix" => Surf::Helix(crate::dialogs_helix::HelixOpts::new(crate::dialogs::length_default(&app.session, "5"))),
        "surface.midsurface" => Surf::Midsurface(crate::dialogs_midsurface::MidOpts::default()),
        "surface.blend" => Surf::Blend { continuity: [Continuity::G1; 2], bulge: [0.0, 0.0], stitch: false },
        "surface.boundary" => Surf::Boundary { continuity: Continuity::G1, crown: 0.0, join: false, curves: Vec::new(), mirrors: Vec::new() },
        "surface.patch" => {
            Surf::Patch { continuity: Continuity::G0, crown: 0.0, edges: Vec::new(), mirrors: Vec::new(), loops: Vec::new(), lost: None }
        }
        "form.refined_weld" => Surf::RefinedWeld,
        "surface.unstitch" => Surf::Unstitch,
        "surface.reverse_normal" => Surf::ReverseNormal,
        "surface.ruled" => {
            Surf::Ruled { distance: crate::dialogs::length_default(&app.session, "10"), mode: 0, angle: "5 deg".into(), flip: false, round: false }
        }
        "surface.trim" => Surf::Trim { extend: false, stitch: false, direction: None, face_normal: false },
        "surface.untrim" => Surf::Untrim { holes: 0, outer: false, in_place: false, full: false, kept: Vec::new() },
        "solid.split_face" => Surf::SplitFace { direction: None, keep_direction: false },
        _ => Surf::simple_start(id)?.0,
    };
    let i = inputs(&k);
    Some((crate::length_input::defaults(&app.session.doc, Kind::Surface(k)), i))
}

/// Whether an offset of `inputs` can meet at corners. Corners and the tolerance are about faces that
/// share an edge: one face alone has none.
fn offset_joins(chain: bool, inputs: &[SelInput]) -> bool {
    chain || items(inputs, 0).len() > 1
}

/// Offset's Advanced, under every other row of its window. True when Enter was pressed in it.
pub(crate) fn offset_advanced(host: &mut impl ToolBody, k: &mut Surf, inputs: &[SelInput]) -> bool {
    let Surf::Offset { chain, tolerance, show_advanced, .. } = k else { return false };
    if !offset_joins(*chain, inputs) {
        return false;
    }
    let tolerance = Field::expr("offset_tolerance", "Tolerance", tolerance, "0.01 mm").with_help(tr!("ui.offset_tolerance_tip"));
    render(host, [Field::advanced("offset_advanced", vec![tolerance]).reveal(std::mem::take(show_advanced))])
}

/// The rows after the inputs; true when Enter was pressed in a field. A choice that adds or
/// removes a pick input (To Object of Extend and Surface Extrude) changes `inputs` and `active`.
/// `opening_offset` is the offset Surface Extrude's Start takes when Offset is first chosen.
pub(crate) fn rows(
    host: &mut impl ToolBody,
    k: &mut Surf,
    inputs: &mut Vec<SelInput>,
    active: &mut usize,
    drafts: &mut crate::dialogs::ModeDrafts,
    opening_offset: String,
) -> bool {
    let mut enter = false;
    match k {
        Surf::Fair { strength, iterations, keep_edges, tolerance } => {
            enter |= render(host, [Field::numeric("strength", Numeric::Number("ui.fair_strength", strength, f64::MIN_POSITIVE..=1.0, 0.01, ""))]);
            enter |= render(host, [Field::numeric("iterations", Numeric::Unsigned("ui.fair_iterations", iterations, 1..=1000, 1.0, ""))]);
            enter |= render(host, [Field::expr("tolerance", "Tolerance", tolerance, solidcraft_ui_text::tr_label("ui.fair_tolerance_default"))]);
            render(host, [Field::section("fair_options", "Options", true, vec![Field::toggle("keep_edges", "ui.fair_keep_edges", keep_edges)])]);
        }
        Surf::Match { order, mirror } => {
            crate::mirror_edges::row(host, "match_order", order, mirror, &Construction::Match.offered(), None);
            crate::mirror_edges::sync_input(inputs, active, drafts, mirror.is_some());
        }
        Surf::Fillet { radius, trim, extend, ftype } => {
            // A hold line sets the radius along the seam, and its round is circular: nothing to choose.
            if items(inputs, FILLET_HOLD).is_empty() {
                let labels = SURFACE_FILLET_TYPES.map(|(label, _)| label);
                render(host, [Field::choice("fillet_type", "Type", ftype, &labels)]);
                let chord = SURFACE_FILLET_TYPES.get(*ftype).is_some_and(|(_, t)| *t == SurfaceFilletType::Chord);
                enter |= render(host, [Field::positive("radius", if chord { "Chord length" } else { "Radius" }, radius, "")]);
            }
            enter |= fillet_trim_rows(host, trim, extend);
        }
        Surf::Chamfer { distance, ctype, distance2, angle, reference, flip, trim, extend } => {
            render(host, [Field::choice("ch_type", "Chamfer Type", ctype, &crate::dialogs::CHAMFER_TYPES)]);
            enter |= render(host, [Field::positive("distance", if *ctype == 0 { "Distance" } else { "Distance 1" }, distance, "")]);
            match *ctype {
                1 => enter |= render(host, [Field::positive("distance_2", "ui.distance_2", distance2, "")]),
                2 => enter |= render(host, [Field::expr("angle", "ui.angle", angle, "")]),
                _ => {}
            }
            if *ctype > 0 {
                let labels = CHAMFER_REFERENCES.map(|(label, ..)| label);
                render(host, [Field::choice("ch_reference", "ui.surface_chamfer_reference", reference, &labels)]);
                render(host, [Field::toggle("flip", "Flip", flip)]);
            }
            enter |= fillet_trim_rows(host, trim, extend);
        }
        Surf::Morph { map_mode, scale, tolerance, flip_u, flip_v, swap_uv, keep_original } => {
            enter |=
                render(host, [Field::choice("morph_map_mode", "ui.morph_map_mode", map_mode, &["ui.morph_normal_to_normal", "ui.morph_translate"])]);
            enter |= render(host, [Field::expr("scale", "ui.morph_scale", scale, "")]);
            enter |= render(host, [Field::expr("tolerance", "Tolerance", tolerance, "")]);
            render(
                host,
                [Field::section(
                    "morph_options",
                    "Options",
                    true,
                    vec![
                        Field::toggle("flip_u", "ui.morph_flip_u", flip_u),
                        Field::toggle("flip_v", "ui.morph_flip_v", flip_v),
                        Field::toggle("swap_uv", "ui.morph_swap_uv", swap_uv),
                        Field::toggle("keep_original", "ui.morph_keep_original", keep_original),
                    ],
                )],
            );
        }
        Surf::Stitch { tolerance, allow_open, stays_surface } => {
            enter |= render(
                host,
                [Field::expr("tolerance", "Tolerance", tolerance, tr!("ui.stitch_tolerance_hint")).with_help(tr!("ui.stitch_tolerance_tip"))],
            );
            render(
                host,
                [Field::options(
                    "stitch_options",
                    vec![
                        Field::toggle("stays_surface", "ui.keep_as_surface", stays_surface).with_help(tr!("ui.stitch_keep_surface_tip")),
                        Field::toggle("allow_open", "ui.stitch_allow_open", allow_open).with_help(tr!("ui.stitch_allow_open_tip")),
                    ],
                )],
            );
        }
        Surf::Thicken { thickness, symmetric, operation } => {
            enter |= render(host, [Field::expr("thickness", "Thickness", thickness, "")]);
            let mut dir = usize::from(*symmetric);
            render(host, [Field::segments("symmetric", "Direction", &mut dir, &["One Side", "Symmetric"], &[])]);
            *symmetric = dir == 1;
            enter |= render(
                host,
                [Field::choice("th_op", "Operation", operation, &crate::dialogs_new_component::LABELS).reveals(&[crate::dialogs::targets::TARGETS])],
            );
        }
        Surf::Extend { distance, to_object, each_other, bounds, mode, level, .. } => {
            let mut extent = if *bounds {
                3
            } else if *each_other {
                2
            } else {
                usize::from(*to_object)
            };
            render(
                host,
                [Field::choice("sx_ext", "Extent Type", &mut extent, &EXTENTS).reveals(&[EXTEND_TO]).with_help(tr!("ui.extend_extent_tip"))],
            );
            *to_object = extent == 1;
            *each_other = extent == 2;
            *bounds = extent == 3;
            drafts.pick(inputs, active, EXTEND_TO, EXTEND_TARGETS, *to_object);
            // Each Other has no distance: the two faces go as far as they need to meet. Nor has
            // Back to Bounds: the face goes as far as its surface does.
            if extent == 0 {
                enter |= render(host, [Field::expr("distance", "Distance", distance, "")]);
            }
            // Back to Bounds is the surface itself: no Type or Continuity to choose.
            if *bounds {
                return enter;
            }
            // Type: the surface goes on, as the Continuity row says, a strip stands square to the
            // surface, or a strip leaves the edges at an angle or along a direction. A strip's own
            // rows follow ([`extend_strip_rows`]). Each Other only continues the faces: it has no
            // Type row.
            let mut kind = match *mode {
                EXTEND_PERPENDICULAR if !*each_other => 1,
                EXTEND_LAW if !*each_other => 2,
                _ => 0,
            };
            if !*each_other {
                render(host, [Field::choice("sx_type", "Type", &mut kind, &EXTEND_TYPES).with_help(tr!("ui.extend_type_tip"))]);
            }
            // The Continuity chosen waits beside a strip's Type, and comes back with Continue.
            if kind > 0 && *mode < EXTEND_LAW {
                *level = *mode;
            }
            if kind == 1 {
                *mode = EXTEND_PERPENDICULAR;
            } else if kind == 2 {
                *mode = EXTEND_LAW;
            } else {
                if *mode >= EXTEND_LAW && !*each_other {
                    *mode = *level;
                }
                // The shared continuity picker, with Natural (the surface itself) first. With a
                // strip's Type waiting for another extent, Each Other's choice is kept beside it.
                let chosen = if *mode >= EXTEND_LAW { level } else { mode };
                let mut level = (*chosen > 0).then_some(*chosen);
                // Natural's own hover line first, then a line per level.
                let levels = extend_levels(level);
                let help = format!("{}\n{}", tr!("ui.extend_natural_tip"), continuity_help(levels, None));
                continuity::field_with_own("sx_cont", "Continuity", "ui.extend_natural", &mut level, levels, &help, |field| render(host, [field]));
                *chosen = level.unwrap_or(0);
            }
        }
        Surf::Revolve { angle, symmetric, .. } => {
            enter |= render(host, [Field::expr("angle", "Angle", angle, "")]);
            let mut dir = usize::from(*symmetric);
            render(host, [Field::segments("symmetric", "Direction", &mut dir, &["One Side", "Symmetric"], &[])]);
            *symmetric = dir == 1;
        }
        Surf::Offset { distance, chain, apart, .. } => {
            enter |= render(host, [Field::expr("distance", "Distance", distance, "")]);
            let mut corners = usize::from(*apart);
            let several = offset_joins(*chain, inputs);
            let mut options = vec![Field::toggle("chain", "Tangent chain", chain)];
            if several {
                options.push(
                    Field::segments("offset_corners", "Corners", &mut corners, &["ui.offset_joined", "ui.offset_apart"], &[])
                        .with_help(tr!("ui.offset_corners_tip")),
                );
            }
            render(host, [Field::section("offset_options", "Options", true, options)]);
            *apart = corners == 1;
        }
        Surf::Ruled { distance, mode, angle, flip, round } => {
            enter |= render(host, [Field::expr("distance", "Distance", distance, "")]);
            enter |= render(host, [Field::choice("ru_mode", "Type", mode, &RULED_MODES.map(|(label, _)| label))]);
            if RULED_MODES.get(*mode).is_some_and(|(_, m)| *m == "angle") {
                enter |= render(host, [Field::expr("angle", "Angle", angle, "")]);
            }
            let mut corner = usize::from(*round);
            render(host, [Field::segments("round", "Corners", &mut corner, &["Mitre", "Round"], &[])]);
            *round = corner == 1;
            render(host, [Field::section("ruled_options", "Options", true, vec![Field::toggle("flip", "Flip", flip)])]);
        }
        Surf::Extrude { distance, direction, to_object, to_next, to_offset, taper, taper_present, start, offset_start } => {
            let old_start = if object_on(inputs, FROM_OBJECT) { 2 } else { usize::from(*offset_start) };
            let mut start_mode = old_start;
            render(host, [Field::choice("se_start", "Start", &mut start_mode, &["Profile Plane", "Offset", "From Object"]).reveals(&[FROM_OBJECT])]);
            if start_mode != old_start {
                *offset_start = start_mode == 1;
                // The From Object input, the same one Extrude picks its object in.
                drafts.object(inputs, active, FROM_OBJECT, start_mode == 2);
                drafts.start_changed(start, old_start, start_mode, opening_offset);
            }
            // From Object takes an offset too, as Extrude's does.
            if start_mode != 0 {
                enter |= render(host, [Field::expr("start_offset", "Offset", start, "")]);
            }
            let mut extent = if *to_object {
                1
            } else if *to_next {
                2
            } else {
                0
            };
            let old_extent = extent;
            render(host, [Field::choice("se_ext", "Extent Type", &mut extent, &EXTRUDE_EXTENTS).reveals(&[crate::dialogs::TO_OBJECT])]);
            *to_object = extent == 1;
            *to_next = extent == 2;
            // The To Object input, the same one Extrude picks its object in.
            drafts.object(inputs, active, crate::dialogs::TO_OBJECT, *to_object);
            if old_extent != extent {
                if old_extent != 1 {
                    drafts.surface_directions[usize::from(old_extent == 2)] = Some(*direction);
                }
                if extent != 1 {
                    *direction =
                        drafts.surface_directions[usize::from(extent == 2)].unwrap_or(if extent == 2 && *direction != 2 { 0 } else { *direction });
                }
            }
            if *to_object {
                // To Object goes one way, toward the object.
                enter |= render(host, [Field::expr("to_offset", "To Offset", to_offset, "")]);
            } else if *to_next {
                // To Next goes one way, along the normal or flipped: no length to type.
                let mut side = usize::from(*direction == 2);
                render(
                    host,
                    [Field::segments(
                        "next_direction",
                        "Direction",
                        &mut side,
                        &TO_NEXT_SIDES.map(|i| EXTRUDE_SIDES.get(i).map_or("", |(label, _)| *label)),
                        &[],
                    )],
                );
                *direction = TO_NEXT_SIDES.get(side).copied().unwrap_or(0);
            } else {
                enter |= render(host, [Field::expr("distance", "Distance", distance, "")]);
                render(host, [Field::segments("direction", "Direction", direction, &EXTRUDE_SIDES.map(|(label, _)| label), &[])]);
                // A taper leans the walls of one side, as Extrude's does.
                if extrude_tapers(*direction) {
                    let before = taper.clone();
                    enter |= render(
                        host,
                        [Field::step("taper", "Taper Angle", taper, "", "1 deg", &|value, delta| {
                            crate::dialogs::angle_step(value, delta, 1.0, None)
                        })],
                    );
                    if *taper != before {
                        *taper_present = !taper.trim().is_empty();
                    }
                }
            }
        }
        Surf::Patch { continuity, crown, edges, mirrors, lost, .. } => {
            // Once the picks change, what is picked is what is wanted, also the same ones again.
            if lost.as_ref().is_some_and(|(_, opened)| opened != items(inputs, 0)) {
                *lost = None;
            }
            crate::mirror_edges::retain(mirrors, inputs);
            // One closed edge takes the Continuity row's choice; the edges of a loop each their own.
            if let [edge @ Sel::Edge { .. }] = items(inputs, 0) {
                let mut side = crate::mirror_edges::of(mirrors, 0, &[edge]).map(|m| m.side.clone());
                crate::mirror_edges::row(host, "pa_cont", continuity, &mut side, &patch_orders(), Some(&patch_corner_note()));
                crate::mirror_edges::set(mirrors, 0, &[edge], side.map(|side| (String::new(), side)));
            } else {
                continuity_row_noted(host, "Continuity", "pa_cont", continuity, &patch_orders(), Some(&patch_corner_note()));
            }
            patch_edge_rows(host, *continuity, edges, mirrors, items(inputs, 0));
            crate::mirror_edges::sync_input(inputs, active, drafts, !mirrors.is_empty());
            // A value a script saved where it shapes nothing stays in view, as it is sent again.
            if patch_takes_fullness(items(inputs, 0), items(inputs, 1), *continuity, (edges, mirrors), &drafts.kept_shape) || *crown != 0.0 {
                enter |= fullness_row(host, "pa_fullness", "ui.fullness", crown, tr!("ui.fullness_patch_tip"));
            }
        }
        Surf::Blend { continuity, bulge, stitch } => {
            let [from, to] = continuity;
            let [from_bulge, to_bulge] = bulge;
            continuity_row(host, "Start continuity", "bl_cont0", from, &blend_orders());
            enter |= render(host, [Field::numeric("from_bulge", Numeric::Number("Start bulge", from_bulge, -0.9..=3.0, 0.01, ""))]);
            continuity_row(host, "End continuity", "bl_cont1", to, &blend_orders());
            enter |= render(host, [Field::numeric("to_bulge", Numeric::Number("End bulge", to_bulge, -0.9..=3.0, 0.01, ""))]);
            render(host, [Field::section("blend_options", "Options", true, vec![Field::toggle("stitch", "Stitch to both bodies", stitch)])]);
        }
        Surf::Boundary { continuity, crown, join, mirrors, .. } => {
            // Every curve on a body's edges takes this row's continuity, except a curve whose own
            // was chosen in the list of curves: that one keeps its own whatever this row says, as
            // Patch keeps an edge's own continuity beside its one for all. Choosing this row's
            // value for such a curve in the list makes it follow this row again
            // (`boundary_curves::chosen`).
            // The row offers what the picks' form builds: a loop of sketch curves up to G3, a
            // network up to G2. A level the form does not build comes down to its highest.
            let orders = boundary_form_orders(boundary_loop_shape(*join, inputs));
            if let Some(top) = orders.last()
                && continuity.order() > top.order()
            {
                *continuity = *top;
            }
            continuity_row(host, "Continuity", "bo_cont", continuity, &orders);
            // A loop of one sketch's curves is no network: none of its sides lies in a mirror plane.
            let mirrored = !mirrors.is_empty() && !boundary_loop_shape(*join, inputs);
            crate::mirror_edges::sync_input(inputs, active, drafts, mirrored);
            let mut op = usize::from(*join);
            render(host, [Field::choice("bo_op", "Operation", &mut op, &BOUNDARY_OPS)]);
            *join = op == 1;
            let smooth = drafts.kept_shape.smooth.unwrap_or(*continuity != Continuity::G0);
            if boundary_shows_fullness(*join, inputs, smooth, *crown) {
                enter |= fullness_row(host, "bo_fullness", "ui.fullness", crown, tr!("ui.fullness_boundary_tip"));
            }
        }
        Surf::Trim { extend, stitch, face_normal, .. } => {
            let mut options = vec![Field::toggle("extend", "Extend to meet", extend), Field::toggle("stitch", "Stitch the kept pieces", stitch)];
            // Only sketch curves are projected; the row shows while some are picked as the
            // tool, or while a saved trim already projects along the normal (Edit Feature).
            let curves_picked = inputs.get(1).is_some_and(|t| t.items.iter().any(|x| matches!(x, Sel::SketchCurve { .. })));
            if curves_picked || *face_normal {
                options.push(
                    Field::toggle("face_normal", "ui.trim_face_normal", face_normal)
                        .with_help(solidcraft_ui_text::tr_by_id("ui.trim_face_normal_tip")),
                );
            }
            render(host, [Field::section("trim_options", "Options", true, options)]);
        }
        Surf::Sweep(opts) => enter |= crate::dialogs_sweep::rows(host, opts, crate::dialogs_sweep::Picks { inputs, active, drafts }, "ss"),
        Surf::OffsetCurve(o) => enter |= crate::dialogs_offset_curve::rows(host, o),
        Surf::Helix(o) => enter |= crate::dialogs_helix::rows(host, o, inputs, active, drafts),
        Surf::Loft { rail_fit, rail_type, merge_tangent, continuity, crown, adapt_guide, guide_alignment, keep_between, .. } => {
            crate::dialogs_sweep::rail_type_row(host, "sl", rail_type);
            let centerline = crate::dialogs_sweep::is_centerline(*rail_type);
            loft_continuity_rows(host, "sl", continuity, Some(tr!("ui.surface_loft_continuity_tip")));
            let [from, to] = continuity;
            let guided = !centerline && inputs.iter().skip(1).any(|input| !input.items.is_empty());
            if guided {
                let initial = guide_alignment.unwrap_or([*adapt_guide; 2]);
                let [mut start, mut end] = initial;
                if matches!(from, Continuity::G1 | Continuity::G2) {
                    render(host, [Field::toggle("sl_align_start_guide", "ui.surface_loft_align_start_guide", &mut start)]);
                }
                if matches!(to, Continuity::G1 | Continuity::G2) {
                    render(host, [Field::toggle("sl_align_end_guide", "ui.surface_loft_align_end_guide", &mut end)]);
                }
                if [start, end] != initial {
                    *guide_alignment = Some([start, end]);
                }
            }
            if !centerline {
                let [from_crown, to_crown] = crown;
                for (id, leaving, amount, weight_label, bulge_label) in [
                    ("sl_from_bulge", *from, from_crown, "ui.surface_loft_start_tangent_weight", "Start bulge"),
                    ("sl_to_bulge", *to, to_crown, "ui.surface_loft_end_tangent_weight", "End bulge"),
                ] {
                    if leaving == Continuity::G0 {
                        continue;
                    }
                    if guided {
                        let initial = 1.0 + *amount;
                        let mut weight = initial;
                        enter |= render(host, [Field::numeric(id, Numeric::Number(weight_label, &mut weight, 0.1..=3.0, 0.01, ""))]);
                        if weight != initial {
                            *amount = weight - 1.0;
                        }
                    } else {
                        enter |= render(host, [Field::numeric(id, Numeric::Number(bulge_label, amount, -0.9..=3.0, 0.01, ""))]);
                    }
                }
                crate::dialogs_sweep::rail_fit_row(host, "sl", rail_fit);
                if !guided
                    && *continuity == [Continuity::G0; 2]
                    && inputs.first().is_none_or(|input| input.items.iter().all(|pick| !matches!(pick, Sel::Edge { .. })))
                {
                    render(host, [Field::toggle("sl_merge_tangent", "ui.surface_loft_merge_tangent", merge_tangent)]);
                }
                // A loft along a centerline is not cut at its sections.
                let picks = inputs.first().map_or(0, |sections| sections.items.len());
                enter |= loft_keep_rows(host, keep_between, picks);
            }
        }
        Surf::SplitFace { direction, keep_direction } => {
            if let Some(tool) = inputs.get_mut(SPLIT_TOOL) {
                tidy_split_tool(&mut tool.items);
            }
            // A saved direction no pick stands for (Edit Feature): used while it is ticked and no
            // direction is picked. Shown whatever the Direction pick holds, so a pick changes only
            // its own value and never the rows around it.
            if let Some(d) = direction {
                let shown = format!("{}, {}, {}", d.x, d.y, d.z);
                render(host, [Field::value("split_face_saved_direction", "ui.split_face_saved_direction", &shown)]);
                render(
                    host,
                    [Field::section(
                        "split_face_options",
                        "Options",
                        true,
                        // Its own value only: a direction picked is used instead while it is
                        // picked and leaves the tick as it is (the tip says so).
                        vec![
                            Field::toggle("keep_direction", "ui.split_face_keep_direction", keep_direction)
                                .with_help(solidcraft_ui_text::tr_by_id("ui.split_face_keep_direction_tip")),
                        ],
                    )],
                );
            }
        }
        Surf::RefinedWeld | Surf::Unstitch | Surf::ReverseNormal => {}
        // Its rows ask the engine for the proposal: drawn by the dense dialog, which holds the app.
        Surf::Midsurface(_) => {}
        // Its rows go by the picked face: drawn by the dense dialog too ([`untrim_rows`]).
        Surf::Untrim { .. } => {}
    }
    enter
}

/// Untrim's rows. Full turn goes with Restore outer boundary, which it takes all the way round, on
/// a face that turns round an axis, the only ones it changes. Turned on, it stays shown for any
/// face, so it can be turned off. It is the last row, so that none moves when it comes or goes.
pub(crate) fn untrim_rows(app: &SolveApp, host: &mut impl ToolBody, k: &mut Surf, inputs: &[SelInput]) -> bool {
    let Surf::Untrim { holes, outer, in_place, full, .. } = k else { return false };
    let enter = render(host, [Field::choice("ut_holes", "Holes", holes, &UNTRIM_HOLES)]);
    let offers_full = *outer && (*full || turns_round(&app.session, items(inputs, 0)));
    let mut options = vec![Field::toggle("outer", "Restore outer boundary", outer), Field::toggle("in_place", "In place (surfaces)", in_place)];
    if offers_full {
        options.push(Field::toggle("full", "ui.untrim_outer_full", full).with_help(tr!("ui.untrim_outer_full_tip")));
    }
    enter | render(host, [Field::section("untrim_options", "Options", true, options)])
}

/// Whether a picked face is held as a cylinder, cone, sphere or torus: Untrim takes those all the
/// way round. One held as a spline has no turn to complete, whatever its shape.
fn turns_round(s: &solidcraft_engine::Session, picks: &[Sel]) -> bool {
    use solidcraft_engine::kernel::{self, FaceLabel, FaceSurface};
    let st = crate::open_meshing::session_world(s);
    picks.iter().any(|pick| {
        let Sel::Face { body, index, .. } = pick else { return false };
        st.body(body).is_some_and(|b| {
            kernel::face_label(&b.body, *index) != FaceLabel::Spline
                && matches!(
                    kernel::guard("untrim face surface", || Ok(kernel::face_surface(&b.body, *index))),
                    Ok(Some(FaceSurface::Cylinder { .. } | FaceSurface::Cone { .. } | FaceSurface::Sphere { .. } | FaceSurface::Torus { .. }))
                )
        })
    })
}

/// What the engine's warning of a Stitch that stays open holds, whatever the body is called.
const STITCH_OPEN: &str = "` remains open (boundary edges: ";

/// What the previewed Stitch warns of, and what to try where it stays open. Said below every row,
/// so that none moves when it comes or goes.
pub(crate) fn stitch_warning(app: &SolveApp, host: &mut impl ToolBody) {
    let Some(warning) = app.preview.warning.as_deref() else { return };
    render(host, [Field::warning("stitch_warning", &crate::i18n::tr_diagnostic(warning))]);
    if warning.contains(STITCH_OPEN) {
        render(host, [Field::hint("stitch_open_hint", tr!("ui.stitch_open_hint")).target("dialog:stitch_open_hint")]);
    }
}

/// Split Face's inputs: the faces, the splitting tool and the direction.
pub(crate) const SPLIT_TOOL: usize = 1;
const SPLIT_DIRECTION: usize = 2;

/// The sketch a curve pick names: its own, or the active sketch's (`None`).
fn pick_sketch(sel: &Sel) -> Option<Option<u64>> {
    match sel {
        Sel::ExternalSketchCurve { sketch, .. } => Some(Some(*sketch)),
        Sel::SketchCurve { sketch, .. } => Some(*sketch),
        _ => None,
    }
}

/// Split Face's tool picks after a pick: a plane or face is the whole tool, and curves are of one
/// sketch, so the last pick replaces a plane, a face or curves of another sketch.
pub(crate) fn tidy_split_tool(picks: &mut Vec<Sel>) {
    let Some(last) = picks.last().cloned() else { return };
    match pick_sketch(&last) {
        Some(sketch) => picks.retain(|x| pick_sketch(x) == Some(sketch)),
        None => *picks = vec![last],
    }
}

/// Whether a view pick into Split Face's tool is a plane, a face or a curve of a planar sketch:
/// the whole tool, taken as the one-pick input took it before 3D curves (#22414), so clicking it
/// again keeps it. A 3D curve is added to the picks and, clicked again, taken out.
pub(crate) fn split_tool_pick_is_whole(s: &solidcraft_engine::Session, picked: &[Sel]) -> bool {
    let st = crate::open_meshing::session_world(s);
    // A curve without its sketch's id is the open sketch's.
    let is_3d_curve =
        |sketch: Option<u64>, id: &str| sketch.or(s.active_sketch).and_then(|k| st.sketch(k)).is_some_and(|ss| ss.sketch.wire_index(id).is_some());
    !picked.iter().any(|x| match x {
        Sel::ExternalSketchCurve { sketch, id } => is_3d_curve(Some(*sketch), id),
        Sel::SketchCurve { sketch, id } => is_3d_curve(*sketch, id),
        _ => false,
    })
}

/// Whether Split Face's tool picks are 3D curves, so the tool takes several picks (one card each).
/// A plane, a face or a planar sketch's curve is one pick, as the input took it before 3D curves
/// (#22414): it shows by name and moves on to the next input.
pub(crate) fn split_tool_takes_several(s: &solidcraft_engine::Session, picks: &[Sel]) -> bool {
    !picks.is_empty() && !split_tool_pick_is_whole(s, picks)
}

/// A curve of the open sketch held without its sketch's id (as a selection made in the sketch
/// holds it), named by that id as a pick in the view names it, so the curves of one sketch stay
/// together in Split Face's tool ([`tidy_split_tool`]).
pub(crate) fn name_open_sketch(active: Option<u64>, picks: &mut [Sel]) {
    let Some(sketch) = active else { return };
    for x in picks.iter_mut() {
        if let Sel::SketchCurve { id, sketch: None } = x {
            *x = Sel::ExternalSketchCurve { sketch, id: std::mem::take(id) };
        }
    }
}

/// Split Face's tool after its picks change: what one split can take ([`tidy_split_tool`]), and
/// several picks only while those are 3D curves ([`split_tool_takes_several`]).
pub(crate) fn sync_split_tool(s: &solidcraft_engine::Session, inputs: &mut [SelInput]) {
    if let Some(tool) = inputs.get_mut(SPLIT_TOOL) {
        name_open_sketch(s.active_sketch, &mut tool.items);
        tidy_split_tool(&mut tool.items);
        tool.multi = split_tool_takes_several(s, &tool.items);
    }
}

/// The tool picks Split Face shows as one card each: every curve picked, unless the tool is one
/// plane, face or curve of a planar sketch (one reference, which its pick field shows alone). A
/// curve the edited split names but its sketch no longer holds gets a card too, so it can be
/// taken out.
fn split_card_picks(s: &solidcraft_engine::Session, picks: &[Sel]) -> Vec<usize> {
    let st = crate::open_meshing::session_world(s);
    let planar = |sketch: Option<u64>, id: &str| sketch.and_then(|k| st.sketch(k)).is_some_and(|ss| ss.sketch.curve_index(id).is_some());
    if let [only] = picks {
        let whole = match only {
            Sel::ExternalSketchCurve { sketch, id } => planar(Some(*sketch), id),
            Sel::SketchCurve { sketch, id } => planar(*sketch, id),
            _ => true,
        };
        if whole {
            return Vec::new();
        }
    }
    picks.iter().enumerate().filter(|(_, x)| pick_sketch(x).is_some()).map(|(at, _)| at).collect()
}

/// Whether input `i` is Split Face's tool showing its curves as cards ([`split_curve_cards`])
/// instead of a list under its pick field.
pub(crate) fn split_tool_cards(s: &solidcraft_engine::Session, kind: &Kind, inputs: &[SelInput], i: usize) -> bool {
    i == SPLIT_TOOL && matches!(kind, Kind::Surface(Surf::SplitFace { .. })) && !split_card_picks(s, items(inputs, i)).is_empty()
}

/// Split Face's curves picked as the tool, one card each under the Splitting tool field: named by
/// its sketch and curve ("Marks · curve w1"), with a remove action that takes out that curve
/// only. Hovering a card lights its curve in the view, as a list row does. Picking in the view
/// still adds and removes curves; the cards follow the picks.
pub(crate) fn split_curve_cards(app: &SolveApp, d: &mut crate::dialogs::Dialog, host: &mut impl ToolBody) {
    struct Card {
        at: usize,
        key: String,
        label: String,
        target: String,
        removed: bool,
        hovered: bool,
    }
    let s = &app.session;
    if !split_tool_cards(s, &d.kind, &d.inputs, SPLIT_TOOL) {
        return;
    }
    let Some(inp) = d.inputs.get(SPLIT_TOOL) else { return };
    let names = app.preferences.origin_plane_names;
    let mut cards: Vec<Card> = split_card_picks(s, &inp.items)
        .into_iter()
        .filter_map(|at| {
            let x = inp.items.get(at)?;
            let label = crate::dialogs::selection_label(s, names, d, inp, x);
            Some(Card {
                at,
                key: format!("split_curve:{x:?}"),
                target: format!("dialog:list:{}:{label}:remove", inp.label),
                label,
                removed: false,
                hovered: false,
            })
        })
        .collect();
    let tip = app.tr("ui.split_face_remove_curve").to_string();
    let fields: Vec<Field> = cards
        .iter_mut()
        .map(|c| {
            Field::reference_card(&c.key, &c.label, "split_face", false, Vec::new())
                .with_card_hover(&mut c.hovered)
                .with_card_delete(solidcraft_ui_intent::form::CardDelete { tooltip: &tip, target: &c.target, clicked: &mut c.removed })
        })
        .collect();
    render(host, fields);
    let hovered = cards.iter().find(|c| c.hovered).and_then(|c| d.inputs.get(SPLIT_TOOL)?.items.get(c.at).cloned());
    if hovered.is_some() || d.list_hover.as_ref().is_some_and(|(j, _)| *j == SPLIT_TOOL) {
        let hover = hovered.map(|x| (SPLIT_TOOL, x));
        if d.list_hover != hover {
            host.request_repaint();
        }
        d.list_hover = hover;
    }
    // A card's remove action takes out its own curve and nothing else.
    if let Some(at) = cards.iter().find(|c| c.removed).map(|c| c.at)
        && let Some(tool) = d.inputs.get_mut(SPLIT_TOOL)
        && at < tool.items.len()
    {
        tool.items.remove(at);
        tool.multi = split_tool_takes_several(s, &tool.items);
        host.request_repaint();
    }
}

/// Whether `a` and `b` hold the same ids, in any order.
fn same_set(a: &[String], b: &[String]) -> bool {
    a.len() == b.len() && a.iter().all(|x| b.contains(x)) && b.iter().all(|x| a.contains(x))
}

/// The ids of the picks that are 3D curves of `sketch`, in pick order.
fn split_wires(app: &SolveApp, sketch: u64, picks: &[Sel]) -> Vec<String> {
    let st = crate::open_meshing::session_world(&app.session);
    let Some(ss) = st.sketch(sketch) else { return Vec::new() };
    picks
        .iter()
        .filter_map(|x| match x {
            Sel::ExternalSketchCurve { id, .. } | Sel::SketchCurve { id, .. } => Some(id.clone()),
            _ => None,
        })
        .filter(|id| ss.sketch.wire_index(id).is_some())
        .collect()
}

/// Whether a curve pick names neither a curve nor a 3D curve of `sketch` (one deleted since a
/// split was saved), so the dialog refuses it rather than splitting with other curves.
fn split_curve_gone(app: &SolveApp, sketch: u64, picks: &[Sel]) -> bool {
    let st = crate::open_meshing::session_world(&app.session);
    let Some(ss) = st.sketch(sketch) else { return false };
    picks.iter().any(|x| match x {
        Sel::ExternalSketchCurve { id, .. } | Sel::SketchCurve { id, .. } => {
            ss.sketch.curve_index(id).is_none() && ss.sketch.wire_index(id).is_none()
        }
        _ => false,
    })
}

/// The ids of every 3D curve of `sketch` when it splits with them all for want of planar curves,
/// as `solid.split_face` does with no 3D curves named (construction geometry aside).
fn every_split_wire(app: &SolveApp, sketch: u64) -> Vec<String> {
    let st = crate::open_meshing::session_world(&app.session);
    match st.sketch(sketch) {
        Some(ss) if ss.sketch.curves.iter().all(|c| c.construction) => ss.sketch.wires.iter().map(|w| w.id.clone()).collect(),
        _ => Vec::new(),
    }
}

/// One body and points on the picked faces of it (none: a whole body picked).
fn body_and_faces(picks: &[Sel]) -> Result<(String, Vec<Value>), String> {
    let body_of = |x: &Sel| match x {
        Sel::Body { name } | Sel::Face { body: name, .. } => Some(name.clone()),
        _ => None,
    };
    let body = picks.iter().find_map(body_of).ok_or("pick a body or some of its faces")?;
    if picks.iter().any(|x| body_of(x).as_ref() != Some(&body)) {
        return Err("pick faces of one body".into());
    }
    let faces = picks.face_points().into_iter().map(pt).collect();
    Ok((body, faces))
}

/// The body of picked edges (all of one body) and a point on each edge.
fn body_and_edges(picks: &[Sel]) -> Result<(String, Vec<Value>), String> {
    let body_of = |x: &Sel| if let Sel::Edge { body, .. } = x { Some(body.clone()) } else { None };
    let body = picks.iter().find_map(body_of).ok_or("pick edges of a body")?;
    if picks.iter().any(|x| body_of(x).as_ref() != Some(&body)) {
        return Err("pick edges of one body".into());
    }
    let edges = picks.iter().filter_map(|x| if let Sel::Edge { point, .. } = x { Some(pt(*point)) } else { None }).collect();
    Ok((body, edges))
}

/// Unstitch's parameters for picks with an edge among them: the edges to open, on one body, which
/// may be picked beside them. Faces are taken out instead, never both.
fn unstitch_edges(app: &SolveApp, picks: &[Sel]) -> Result<Value, String> {
    if picks.iter().any(|x| matches!(x, Sel::Face { .. })) {
        return Err(tr!(app, "ui.unstitch_faces_or_edges").to_string());
    }
    let edges: Vec<Sel> = picks.iter().filter(|x| matches!(x, Sel::Edge { .. })).cloned().collect();
    let (body, points) = body_and_edges(&edges)?;
    if picks.iter().any(|x| matches!(x, Sel::Body { name } if *name != body)) {
        return Err("pick edges of one body".into());
    }
    Ok(json!({"body": body, "faces": [], "edges": points}))
}

/// The sketch, profiles and curves of a surface builder's picks (all in one sketch).
fn sheet_picks(app: &SolveApp, picks: &[Sel]) -> Result<Value, String> {
    let profiles: Vec<(u64, usize)> = picks.profiles();
    let curves: Vec<String> = picks.curve_ids();
    let sketch = match profiles.first() {
        Some((sk, _)) => *sk,
        None => crate::dialogs::picks_sketch(app, picks, None).ok_or("the curves must be in one sketch")?,
    };
    if profiles.iter().any(|(sk, _)| *sk != sketch) {
        return Err("the profiles and curves must be in one sketch".into());
    }
    let mut p = json!({ "sketch": sketch });
    if !curves.is_empty() {
        p["curves"] = json!(curves);
    }
    if !profiles.is_empty() {
        p["profiles"] = json!(profiles.iter().map(|(_, i)| *i).collect::<Vec<_>>());
    }
    Ok(p)
}

/// A surface builder's stored picks as selections again: its profiles, then its curves.
fn sheet_sels(app: &SolveApp, sketch: u64, profiles: Option<&ProfileSel>, curves: &[String]) -> Vec<Sel> {
    let st = crate::open_meshing::session_world(&app.session);
    let mut sels: Vec<Sel> = match (profiles, st.sketch(sketch)) {
        (Some(sel), Some(ss)) => crate::dialogs::profile_indices(ss, sel).into_iter().map(|index| Sel::Profile { sketch, index }).collect(),
        _ => Vec::new(),
    };
    sels.extend(curves.iter().map(|id| crate::selection::curve_pick(id, sketch, app.session.active_sketch)));
    sels
}

/// The closed 3D loops of a sketch that the picked curves bound (#16186), by their indices in
/// `sketch.inspect`'s list. A curve of a 3D sketch that closes a loop in a plane of its own is the
/// boundary of a patch in that plane, and one of a loop that lies in no plane that of a fitted
/// patch (#34059), so the loop is what the patch takes, not the one curve picked. Nothing when the
/// picks are no curves.
///
/// A curve can bound two loops: the edge of a hole bounds the plate and the plug that fits it. A curve that stands
/// for a loop the edited patch was made on (`kept`) means that loop alone; any other means every loop it bounds.
fn patch_3d_loops(app: &SolveApp, picks: &[Sel], kept: &[(u64, usize, Vec<String>)]) -> Result<Option<(u64, Vec<usize>)>, String> {
    let ids = picks.curve_ids();
    if ids.is_empty() {
        return Ok(None);
    }
    let sk = crate::dialogs::picks_sketch(app, picks, None).ok_or("the curves must be in one sketch")?;
    let st = crate::open_meshing::session_world(&app.session);
    let Some(ss) = st.sketch(sk) else { return Err("the curves are not in a sketch any more".into()) };
    // In the order the curves were picked, not the sketch's: a Patch taken back into the dialog lists
    // its loops as stored, and confirming it unchanged must store them as they were (#35243).
    let distinct = |ids: &mut dyn Iterator<Item = &String>| {
        let mut seen: Vec<String> = Vec::new();
        for id in ids {
            if !seen.contains(id) {
                seen.push(id.clone());
            }
        }
        seen
    };
    // A curve can stand for two of them (neighbouring sides of a pyramid), so their order can't be read from the picks.
    if kept.iter().all(|(sketch, ..)| *sketch == sk) && distinct(&mut ids.iter()) == distinct(&mut kept.iter().flat_map(|(_, _, curves)| curves)) {
        return Ok(Some((sk, kept.iter().map(|(_, i, _)| *i).collect())));
    }
    let listed = ss.closed_3d_loops();
    let mut loops: Vec<usize> = Vec::new();
    for id in &ids {
        let mut own = kept.iter().filter(|(sketch, _, curves)| *sketch == sk && curves.contains(id)).map(|(_, i, _)| *i).peekable();
        if own.peek().is_some() {
            for i in own {
                if !loops.contains(&i) {
                    loops.push(i);
                }
            }
            continue;
        }
        for (i, l) in listed.iter().enumerate() {
            if l.bounded_by(id) && !loops.contains(&i) {
                loops.push(i);
            }
        }
    }
    if loops.is_empty() {
        return Err("the curve must bound a loop of 3D curves".into());
    }
    Ok(Some((sk, loops)))
}

/// A splitting or trimming tool: a plane by name, a planar face as its plane, or any other
/// face as {body, point} (its surface extended). The face an edited feature was made with
/// ([`KEPT_TOOL`]) stays that face, flat or not, so the feature goes on following it (#38548).
fn tool(app: &SolveApp, extra: &Map<String, Value>, sel: Option<&Sel>) -> Result<(&'static str, Value), String> {
    match sel {
        Some(Sel::Plane { name, feature }) => Ok(("plane", json!(Sel::pick_key(name, *feature)))),
        Some(Sel::Face { body, point, .. }) if extra.get(KEPT_TOOL) == Some(&tool_face(body, *point)) => Ok(("tool", tool_face(body, *point))),
        Some(Sel::Face { body, index, point }) => match crate::dialogs::planar_face(&app.session, body, *index) {
            Some((_, n)) => Ok(("plane", json!({"origin": pt(*point), "normal": pt(n)}))),
            None => Ok(("tool", tool_face(body, *point))),
        },
        _ => Err("pick a plane or a face as the tool".into()),
    }
}

/// A tool face as the commands take it.
fn tool_face(body: &str, point: Vec3) -> Value {
    json!({"body": body, "point": pt(point)})
}

/// Notes in `kept` the tool face `picks` shows for an edited feature that has one (`tool`): while it
/// is the pick, OK sends the face itself, not the plane a flat one lies on.
fn keep_tool_face(kept: &mut Map<String, Value>, tool: Option<&FaceAt>, picks: &[Sel]) {
    if let (Some(_), [Sel::Face { body, point, .. }]) = (tool, picks) {
        kept.insert(KEPT_TOOL.into(), tool_face(body, *point));
    }
}

/// The sketch a splitting tool names: the sketch of the curve picked in the viewport (#17555).
fn tool_sketch(app: &SolveApp, picks: &[Sel]) -> Option<u64> {
    picks.iter().find_map(|sel| match sel {
        Sel::ExternalSketchCurve { sketch, .. } => Some(*sketch),
        Sel::SketchCurve { sketch: Some(sketch), .. } => Some(*sketch),
        Sel::SketchCurve { .. } => crate::dialogs::picks_sketch(app, picks, None),
        _ => None,
    })
}

/// The tool input's pick for a sketch: one of its curves stands for the whole sketch, whose
/// curves divide the face (#17555).
fn sketch_tool(app: &SolveApp, sketch: u64) -> Option<Sel> {
    let st = crate::open_meshing::session_world(&app.session);
    let ss = st.sketch(sketch)?;
    let id = ss.sketch.curves.iter().find(|c| !c.construction).map(|c| c.id.clone())?;
    Some(Sel::ExternalSketchCurve { sketch, id })
}

/// One curve of a boundary surface as the dialog picks it: sketch curves of one sketch, or edges
/// of one body, that meet end to end.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Chain {
    Sketch { sketch: u64, ids: Vec<String> },
    Edges { body: String, points: Vec<Vec3> },
}

/// The picks grouped into curves: picks of one sketch (or one body) whose ends meet run on into
/// one chain, in the order they were first picked; anything else is a curve of its own. Each
/// chain comes with the picks it holds (indices into `picks`, in pick order), so a list of
/// curves and the command group the picks alike.
pub(crate) fn grouped(s: &solidcraft_engine::Session, picks: &[Sel]) -> Result<Vec<(Chain, Vec<usize>)>, String> {
    let st = crate::open_meshing::session_world(s);
    // Each pick: what it belongs to (a sketch or a body), its ends, and how it joins a chain.
    let mut parts: Vec<(Chain, [Vec3; 2])> = Vec::with_capacity(picks.len());
    for x in picks {
        match x {
            Sel::SketchCurve { id, .. } => {
                let sketch = crate::dialogs::picks_sketch_in(s, std::slice::from_ref(x), None).ok_or("a picked curve is no longer in a sketch")?;
                let ss = st.sketch(sketch).ok_or("a picked curve's sketch has not been solved")?;
                let ends = if let Some(ci) = ss.sketch.curve_index(id) {
                    let segs = ss.sketch.exact_pieces(ci);
                    match (segs.first(), segs.last()) {
                        (Some(a), Some(b)) => [ss.plane.to_world(a.start()), ss.plane.to_world(b.end())],
                        _ => return Err(format!("curve `{id}` has no geometry")),
                    }
                } else {
                    let w = ss.sketch.wire_index(id).and_then(|wi| ss.sketch.wires.get(wi)).ok_or("a picked curve is no longer in a sketch")?;
                    // A drawn line, arc or spline passes through its first and last defining
                    // points. Included wires store their ends in the placed polyline.
                    let ends = if w.fit.is_empty() { &w.pts } else { &w.fit };
                    match (ends.first(), ends.last()) {
                        (Some(a), Some(b)) => [*a, *b],
                        _ => return Err(format!("curve `{id}` has no geometry")),
                    }
                };
                parts.push((Chain::Sketch { sketch, ids: vec![id.clone()] }, ends));
            }
            Sel::Edge { body, index, point } => {
                let b = st.body(body).ok_or("a picked edge's body is gone")?;
                let m = b.mesh();
                let e = m.edges.get(*index).ok_or("a picked edge is gone")?;
                let (Some(a), Some(z)) = (e.first(), e.last()) else { return Err("a picked edge has no points".into()) };
                parts.push((Chain::Edges { body: body.clone(), points: vec![*point] }, [*a, *z]));
            }
            _ => return Err("pick sketch curves or edges".into()),
        }
    }
    let same_source = |a: &Chain, b: &Chain| match (a, b) {
        (Chain::Sketch { sketch: x, .. }, Chain::Sketch { sketch: y, .. }) => x == y,
        (Chain::Edges { body: x, .. }, Chain::Edges { body: y, .. }) => x == y,
        _ => false,
    };
    let meet = |a: &[Vec3; 2], b: &[Vec3; 2]| a.iter().any(|p| b.iter().any(|q| p.dist(*q) <= 1e-6 * (1.0 + p.len())));
    // Union the picks that meet, keeping the first pick of each chain in front.
    let mut group: Vec<usize> = (0..parts.len()).collect();
    fn root(group: &[usize], mut i: usize) -> usize {
        while let Some(&g) = group.get(i) {
            if g == i {
                break;
            }
            i = g;
        }
        i
    }
    for i in 0..parts.len() {
        for j in 0..i {
            let (Some((ci, ei)), Some((cj, ej))) = (parts.get(i), parts.get(j)) else { continue };
            if same_source(ci, cj) && meet(ei, ej) {
                let (ri, rj) = (root(&group, i), root(&group, j));
                if let Some(g) = group.get_mut(ri.max(rj)) {
                    *g = ri.min(rj);
                }
            }
        }
    }
    let mut out: Vec<(usize, Chain, Vec<usize>)> = Vec::new();
    for (i, (part, _)) in parts.into_iter().enumerate() {
        let r = root(&group, i);
        match out.iter_mut().find(|(k, ..)| *k == r) {
            Some((_, Chain::Sketch { ids, .. }, held)) => {
                if let Chain::Sketch { ids: more, .. } = part {
                    ids.extend(more);
                }
                held.push(i);
            }
            Some((_, Chain::Edges { points, .. }, held)) => {
                if let Chain::Edges { points: more, .. } = part {
                    points.extend(more);
                }
                held.push(i);
            }
            None => out.push((r, part, vec![i])),
        }
    }
    Ok(out.into_iter().map(|(_, c, held)| (c, held)).collect())
}

/// The sketch of a boundary's loop patch: two to four sketch curves of one sketch in Curves and
/// nothing across. None: the picks make a curve network.
pub(crate) fn boundary_loop(s: &solidcraft_engine::Session, join: bool, inputs: &[SelInput]) -> Option<u64> {
    boundary_loop_shape(join, inputs).then(|| crate::dialogs::picks_sketch_in(s, items(inputs, 0), None)).flatten()
}

/// Whether the picks have the loop patch's shape: two to four sketch curves, nothing across and
/// no Join ([`boundary_loop`] also needs them in one sketch).
fn boundary_loop_shape(join: bool, inputs: &[SelInput]) -> bool {
    let (picks, across) = (items(inputs, 0), items(inputs, 1));
    across.is_empty() && !join && picks.curve_ids().len() == picks.len() && (2..=4).contains(&picks.len())
}

/// Whether Boundary Surface shows Fullness: for a loop of three or four curves of one sketch, and
/// for two where the surface leaves one Tangent or higher (`smooth`; with both at Position it runs
/// straight from one to the other). A saved value on two curves at Position stays in view. A network
/// takes none.
fn boundary_shows_fullness(join: bool, inputs: &[SelInput], smooth: bool, crown: f64) -> bool {
    let picks = items(inputs, 0);
    let mut named = picks.iter().filter_map(pick_sketch);
    let one_sketch = named.next().is_none_or(|first| named.all(|k| k == first));
    boundary_loop_shape(join, inputs) && one_sketch && (picks.len() > 2 || smooth || crown != 0.0)
}

pub(crate) const SPLIT_MISSING_TARGET: &str = "_split_missing_target";
/// The tool face Edit Feature showed for a Trim or a Split Face ([`keep_tool_face`]). It stays in the
/// window: the command gets `tool` or `plane`.
const KEPT_TOOL: &str = "_kept_tool";

/// What goes with the reference face Edit Feature found again for an Angle extension: the edges round
/// it, the two vertices of each edge of its body, edge after edge, and the pick Measure from shows it
/// by, where it does: `{body, edges, vertices, face}`.
/// They stay in the window ([`keeps_reference_face`]).
const KEPT_FACE_EDGES: &str = "_kept_face_edges";

/// Whether an Angle extension's saved reference face goes with the edges picked now: while each chain
/// of them (edges that share a vertex) has an edge round it, as the command asks of it. With other
/// edges, which it can't lie beside, Measure from is empty and the command takes the face beside them.
fn keeps_reference_face(extra: &Map<String, Value>, picks: &[Sel]) -> bool {
    let Some(kept) = extra.get(KEPT_FACE_EDGES) else { return true };
    let list = |key: &str| kept.get(key).and_then(Value::as_array);
    let (round, vertices) = (list("edges"), list("vertices"));
    // Each chain's vertices, and whether one of its edges is round the face.
    let mut chains: Vec<(Vec<&Value>, bool)> = Vec::new();
    for pick in picks {
        let Sel::Edge { body, index, .. } = pick else { continue };
        let here = kept.get("body") == Some(&json!(body));
        let mut ends: Vec<&Value> = vertices.filter(|_| here).map(|v| v.iter().skip(2 * *index).take(2).collect()).unwrap_or_default();
        let mut beside = here && round.is_some_and(|e| e.contains(&json!(index)));
        chains.retain(|(others, held)| {
            let joined = others.iter().any(|v| ends.contains(v));
            if joined {
                ends.extend(others);
                beside |= *held;
            }
            !joined
        });
        chains.push((ends, beside));
    }
    !chains.is_empty() && chains.iter().all(|(_, beside)| *beside)
}

/// Whether `face`, picked in Measure from, is the saved one and the edges picked now have left it
/// ([`keeps_reference_face`]). One picked in the window stays until it is taken out.
fn left_by_its_edges(extra: &Map<String, Value>, picks: &[Sel], face: &Sel) -> bool {
    shown_reference_face(extra).as_ref() == Some(face) && !keeps_reference_face(extra, picks)
}

/// The pick Measure from shows the saved reference face by ([`KEPT_FACE_EDGES`]).
fn shown_reference_face(extra: &Map<String, Value>) -> Option<Sel> {
    serde_json::from_value(extra.get(KEPT_FACE_EDGES)?.get("face")?.clone()).ok()
}

/// Whether a reference face kept as saved, without a pick, stands: there is one, and it goes with the
/// edges picked now ([`keeps_reference_face`]). While no edge is picked it waits.
pub(crate) fn saved_face_stands(extra: &Map<String, Value>, inputs: &[SelInput]) -> bool {
    let edges = items(inputs, 0);
    extra.contains_key("face") && (edges.is_empty() || keeps_reference_face(extra, edges))
}

/// The command a surface dialog makes.
pub fn commands(app: &SolveApp, k: &Surf, inputs: &[SelInput], extra: &Map<String, Value>) -> Result<Vec<(String, Value)>, String> {
    commands_in(app, app.session.active_component, k, inputs, extra)
}

/// [`commands`] for a surface of component `made_in`: the active one, or that of the feature edited.
pub(crate) fn commands_in(
    app: &SolveApp,
    made_in: u64,
    k: &Surf,
    inputs: &[SelInput],
    extra: &Map<String, Value>,
) -> Result<Vec<(String, Value)>, String> {
    let need = |i: usize, what: &str| if items(inputs, i).is_empty() { Err(format!("select {what} first")) } else { Ok(()) };
    let (cmd, mut p) = match k {
        Surf::Extrude { distance, direction, to_object, to_next, to_offset, taper, taper_present, start, .. } => {
            need(0, "profiles or curves to extrude")?;
            let mut p = sheet_picks(app, items(inputs, 0))?;
            // Sent empty too: an edit that leaves it out keeps the stored offset.
            p["start_offset"] = json!(start.trim());
            if *to_next {
                p["to_next"] = json!(true);
                p["direction"] = json!(if *direction == 2 { "negative" } else { "positive" });
            } else if *to_object {
                p["to"] = crate::dialogs::to_object_point(inputs).ok_or("select the face or point to extrude to")?;
                if !to_offset.trim().is_empty() {
                    p["to_offset"] = json!(to_offset);
                }
            } else {
                p["distance"] = json!(distance);
                p["direction"] = json!(EXTRUDE_SIDES.get(*direction).map_or("positive", |(_, d)| *d));
                // As Extrude sends its taper: one the feature has, or one that is not zero (a
                // text that is no angle goes too, so the command says so).
                let tapered = app.session.doc.eval(taper, ValueKind::Angle).map(|v| v.abs() > 1e-12).unwrap_or(!taper.trim().is_empty());
                if extrude_tapers(*direction) && (*taper_present || tapered) {
                    p["taper"] = json!(taper);
                }
            }
            if object_on(inputs, FROM_OBJECT) {
                p["from"] = object_point(inputs, FROM_OBJECT).ok_or("select the object to extrude from")?;
            }
            ("surface.extrude", p)
        }
        Surf::Revolve { angle, symmetric, axis } => {
            need(0, "profiles or curves to revolve")?;
            let mut p = sheet_picks(app, items(inputs, 0))?;
            // Same as a solid revolve: a bare curve id is resolved on this profile sketch, where
            // it can name a different line than the one the pick highlights (#7452, #3726).
            let profile_sketch = p.get("sketch").and_then(Value::as_u64);
            p["axis"] = match items(inputs, 1).first() {
                Some(Sel::Axis { name, feature }) => json!(Sel::pick_key(name, *feature)),
                Some(curve @ Sel::SketchCurve { .. }) => crate::dialogs::sketch_curve_axis(app, curve, profile_sketch)?,
                Some(x) => crate::dialogs::axis_param(app, x)?,
                None => axis.clone().ok_or("select an axis")?,
            };
            p["angle"] = json!(angle);
            if *symmetric {
                p["symmetric"] = json!(true);
            }
            ("surface.revolve", p)
        }
        Surf::Sweep(opts) => {
            need(0, "profiles or curves to sweep")?;
            need(1, "the path")?;
            // The profile is the edges of a body or the profiles and curves of a sketch (#14313).
            let mut p = match crate::dialogs_sweep::edge_profile(items(inputs, 0))? {
                Some((body, edges)) => json!({"profile_body": body, "profile_edges": edges}),
                None => sheet_picks(app, items(inputs, 0))?,
            };
            // The path is a chain of a body's edges or the curves of a sketch (#2216).
            if let Some((body, edges)) = crate::dialogs_sweep::edge_path(&app.session, &crate::dialogs::path_picks(&app.session, items(inputs, 1)))? {
                p["path_body"] = json!(body);
                p["path_edges"] = json!(edges);
            } else {
                let path: Vec<String> = items(inputs, 1).curve_ids();
                p["path_sketch"] = json!(
                    crate::dialogs::picks_sketch(app, items(inputs, 1), p["sketch"].as_u64()).ok_or("the path curves must be in one other sketch")?
                );
                p["path"] = json!(path);
            }
            crate::dialogs_sweep::params(app, opts, inputs, &mut p)?;
            ("surface.sweep", p)
        }
        Surf::Loft { rail_fit, rail_type, merge_tangent, continuity, crown, adapt_guide, guide_alignment, keep_between, stored } => {
            need(0, "the sections")?;
            // Each picked profile is a section, and so is each chain of picked curves (those of
            // one sketch that meet end to end), in the order of their first pick: two sections
            // can come from one sketch (#8221). Body edge chains are also sections. The picks a
            // stored section came back as are that section again, as it is stored (#36436). The
            // dialog lists them so (#34781).
            let mut sections: Vec<Value> = Vec::new();
            for (section, _) in crate::loft_sections::surface(&app.session, items(inputs, 0), stored)? {
                sections.push(match section {
                    SurfaceSection::Stored(own) => own.section.clone(),
                    SurfaceSection::Profile { sketch, index } => json!({"sketch": sketch, "profiles": [index]}),
                    SurfaceSection::Chain(Chain::Sketch { sketch, ids }) => json!({"sketch": sketch, "curves": ids}),
                    SurfaceSection::Chain(Chain::Edges { body, points }) => {
                        json!({"body": body, "edges": points.into_iter().map(pt).collect::<Vec<_>>()})
                    }
                });
            }
            if sections.len() < 2 {
                return Err("pick at least two sections".into());
            }
            let count = sections.len();
            let mut p = json!({ "sections": sections });
            if *continuity != [Continuity::G0; 2] {
                p["continuity"] = json!(continuity.map(Continuity::as_str));
            }
            if *crown != [0.0; 2] {
                p["crown"] = json!(crown);
            }
            let rails: Vec<&[Sel]> = (1..inputs.len()).map(|i| items(inputs, i)).collect();
            let guided = crate::dialogs_sweep::rail_params(app, *rail_fit, &rails, &mut p)?;
            let centerline = crate::dialogs_sweep::is_centerline(*rail_type);
            if centerline {
                crate::dialogs_sweep::rails_as_centerline(&mut p)?;
            } else if *merge_tangent
                && !guided
                && *continuity == [Continuity::G0; 2]
                && items(inputs, 0).iter().all(|pick| !matches!(pick, Sel::Edge { .. }))
            {
                p["merge_tangent"] = json!(true);
            }
            if guided && !centerline && *continuity != [Continuity::G0; 2] {
                if let Some([first, last]) = *guide_alignment {
                    let [start, end] = *continuity;
                    p["guide_alignment"] =
                        json!([first && matches!(start, Continuity::G1 | Continuity::G2), last && matches!(end, Continuity::G1 | Continuity::G2)]);
                } else if *adapt_guide {
                    p["adapt_guide"] = json!(true);
                }
            }
            if centerline {
                crate::loft_handles::no_shape_params(extra, &mut p);
            } else {
                // Connectors and end leaves set with the canvas handles (#16528).
                crate::loft_handles::shape_params(extra, count, &mut p);
            }
            // Each end's continuity, as the dialog shows it (#20545).
            p["continuity"] = json!(continuity.map(Continuity::as_str));
            if let Some([first, second]) = *keep_between
                && !crate::dialogs_sweep::is_centerline(*rail_type)
            {
                if second >= count {
                    return Err(format!("there is no section {} to keep the loft up to: it has {count}", second + 1));
                }
                if first >= second {
                    return Err("keep the loft between two different sections, the first one before the second".into());
                }
                p["keep_between"] = json!([first, second]);
            }
            ("surface.loft", p)
        }
        Surf::Blend { continuity, bulge, stitch } => {
            need(0, "the edges the blend leaves")?;
            need(1, "the edges the blend arrives at")?;
            let side = |i: usize| -> Result<Value, String> {
                let (body, edges) = body_and_edges(items(inputs, i))?;
                Ok(json!({"body": body, "edges": edges}))
            };
            let mut p = json!({
                "from": side(0)?,
                "to": side(1)?,
                "continuity": continuity.map(Continuity::as_str),
                "bulge": bulge,
            });
            if *stitch {
                p["stitch"] = json!(true);
            }
            // The first align point is where the From end leaves towards, the second the To end.
            let align = items(inputs, 2);
            if !align.is_empty() {
                let points: Vec<Value> = align.iter().filter_map(|x| crate::primitive_placement::world_point(&app.session, x)).map(pt).collect();
                if points.len() != 2 || align.len() != 2 {
                    return Err("pick two align points: one the From edges leave towards, then one for the To edges".into());
                }
                p["align"] = json!(points);
            }
            ("surface.blend", p)
        }
        Surf::Boundary { continuity, crown, join, curves, mirrors } => {
            need(0, "the curves (sketch curves or edges)")?;
            // Two to four sketch curves of one sketch and nothing across: the loop patch.
            match boundary_loop(&app.session, *join, inputs) {
                Some(sk) => {
                    let mut p = json!({"sketch": sk, "curves": items(inputs, 0).curve_ids()});
                    // Orders that differ from side to side (kept from the feature) stand as they are.
                    if !extra.contains_key("continuity") {
                        p["continuity"] = json!(continuity.as_str());
                    }
                    if *crown != 0.0 {
                        p["crown"] = json!(crown);
                    }
                    ("surface.boundary", p)
                }
                None => {
                    // Each curve as the list names it (U1…, V1…): a curve on a body's edges with
                    // its own continuity and tangent strength, else the Continuity row's.
                    let side = |input: usize| -> Result<Vec<Value>, String> {
                        let picks = items(inputs, input);
                        let curve = |(c, held): (Chain, Vec<usize>)| -> Result<Value, String> {
                            let sels: Vec<&Sel> = held.iter().filter_map(|k| picks.get(*k)).collect();
                            let mirrored = crate::mirror_edges::of(mirrors, input, &sels);
                            let (mut v, own) = match c {
                                Chain::Sketch { sketch, ids } => (json!({"sketch": sketch, "curves": ids}), (Continuity::G0, None)),
                                Chain::Edges { body, points } => (
                                    json!({"body": body, "edges": points.iter().map(|p| pt(*p)).collect::<Vec<_>>()}),
                                    crate::boundary_curves::sent(curves, *continuity, input, &sels),
                                ),
                            };
                            let strength = if let Some(m) = mirrored {
                                crate::mirror_edges::send(app, made_in, inputs, &sels, &m.side, "continuity", &mut v)?;
                                crate::boundary_curves::sent_strength(&m.strength)
                            } else {
                                let (g, strength) = own;
                                if g != Continuity::G0 {
                                    v["continuity"] = json!(g.as_str());
                                }
                                strength
                            };
                            if let Some(strength) = strength {
                                v["strength"] = json!(strength);
                            }
                            Ok(v)
                        };
                        grouped(&app.session, picks)?.into_iter().map(curve).collect()
                    };
                    let u: Vec<Value> = side(0)?;
                    let v: Vec<Value> = side(1)?;
                    let mut p = json!({"u": u});
                    if !v.is_empty() {
                        p["v"] = json!(v);
                    }
                    if *join {
                        p["operation"] = json!("join");
                    }
                    ("surface.boundary", p)
                }
            }
        }
        Surf::Patch { continuity, crown, edges: own, mirrors, loops: kept, lost } => {
            need(0, "a boundary (sketch profiles, a loop of 3D curves or a loop of edges)")?;
            let picks = items(inputs, 0);
            // Left as it opened, it would be saved without the loop that is gone.
            if let Some((sketch, _)) = lost.as_ref().filter(|(_, opened)| opened == picks) {
                let sketch = app.session.doc.feature(*sketch).map(|f| f.name.clone()).unwrap_or_default();
                return Err(format!("a 3D loop of this patch is no longer in sketch `{sketch}`: clear Boundary and pick what the patch should fill"));
            }
            let profiles: Vec<(u64, usize)> = picks.profiles();
            let mut p = if let Some((sk, _)) = profiles.first() {
                let idx: Vec<usize> = profiles.iter().filter(|(s, _)| s == sk).map(|(_, i)| *i).collect();
                let mut p = json!({"sketch": sk, "profiles": idx});
                // A Patch with sketch-plane profiles and 3D loops keeps both (#35243).
                if let Some((loops_sketch, loops)) = patch_3d_loops(app, picks, kept)? {
                    if loops_sketch != *sk {
                        return Err("the profiles and the 3D curves must be in one sketch".into());
                    }
                    p["profiles_3d"] = json!(loops);
                }
                p
            } else if let Some((sk, loops)) = patch_3d_loops(app, picks, kept)? {
                json!({"sketch": sk, "profiles_3d": loops})
            } else {
                let edges: Vec<Value> = picks.edge_points().into_iter().map(pt).collect();
                let body = picks.iter().find_map(|x| if let Sel::Edge { body, .. } = x { Some(body.clone()) } else { None });
                let mut p = json!({"edges": edges, "body": body});
                // The edges with a continuity of their own go as `{all, edges}`, the rest as one word.
                let mut entries: Vec<Value> = own
                    .iter()
                    .filter(|e| picks.iter().any(|x| patch_edge_holds(e, x) && crate::mirror_edges::of(mirrors, 0, &[x]).is_none()))
                    .map(|e| json!({"edge": pt(e.point), "g": e.g.as_str()}))
                    .collect();
                for x in picks {
                    if let (Sel::Edge { point, .. }, Some(m)) = (x, crate::mirror_edges::of(mirrors, 0, &[x])) {
                        let mut entry = json!({"edge": pt(*point)});
                        crate::mirror_edges::send(app, made_in, inputs, &[x], &m.side, "g", &mut entry)?;
                        entries.push(entry);
                    }
                }
                if !entries.is_empty() {
                    p["continuity"] = json!({"all": continuity.as_str(), "edges": entries});
                } else if *continuity != Continuity::G0 {
                    p["continuity"] = json!(continuity.as_str());
                }
                let points: Vec<Value> = items(inputs, 1)
                    .iter()
                    .filter_map(|x| match x {
                        Sel::Vertex { point, .. } | Sel::Face { point, .. } => Some(pt(*point)),
                        _ => None,
                    })
                    .collect();
                if !points.is_empty() {
                    p["points"] = json!(points);
                }
                p
            };
            if *crown != 0.0 {
                p["crown"] = json!(crown);
            }
            ("surface.patch", p)
        }
        Surf::Offset { chain, tolerance, .. } => {
            need(0, "the faces to offset")?;
            let (body, faces) = body_and_faces(items(inputs, 0))?;
            if faces.is_empty() {
                return Err("pick faces to offset".into());
            }
            let mut p = json!({"body": body, "faces": faces});
            if *chain {
                p["chain"] = json!(true);
            }
            put(&mut p, &[("tolerance", tolerance)]);
            ("surface.offset", p)
        }
        Surf::Ruled { distance, mode, angle, flip, round } => {
            need(0, "the edges to rule from")?;
            let (body, edges) = body_and_edges(items(inputs, 0))?;
            let mode = RULED_MODES.get(*mode).map_or("normal", |(_, m)| *m);
            let mut p = json!({"body": body, "edges": edges, "distance": distance, "mode": mode});
            if mode == "angle" {
                p["angle"] = json!(angle);
            }
            if let Some(Sel::Face { body: fb, point, .. }) = items(inputs, 1).first() {
                if *fb != body {
                    return Err("the reference face must be on the edges' body".into());
                }
                p["face"] = pt(*point);
            }
            // A picked direction, else the one the feature was made with (Edit Feature).
            let kept = extra.get("direction").and_then(|v| serde_json::from_value::<[f64; 3]>(v.clone()).ok()).map(|a| Vec3::new(a[0], a[1], a[2]));
            let dir = match items(inputs, 2).first() {
                Some(x) => Some(crate::dialogs::picked_axis(app, x).ok_or("the direction must be an axis, a sketch line or a straight edge")?.1),
                None => kept,
            };
            match (mode, dir) {
                ("angle" | "direction", Some(d)) => p["direction"] = pt(d),
                ("direction", None) => return Err("select a direction (an axis, a sketch line or a straight edge) first".into()),
                _ => {}
            }
            if *flip {
                p["flip"] = json!(true);
            }
            if *round {
                p["corners"] = json!("round");
            }
            ("surface.ruled", p)
        }
        Surf::Fair { tolerance, .. } => {
            let (body, faces) = body_and_faces(items(inputs, 0))?;
            let mut p = json!({"body": body, "faces": faces});
            put(&mut p, &[("tolerance", tolerance)]);
            ("surface.fair", p)
        }
        Surf::Fillet { .. } | Surf::Chamfer { .. } => {
            let a = fillet_face(items(inputs, 0), "first")?;
            let b = fillet_face(items(inputs, 1), "second")?;
            let cmd = if matches!(k, Surf::Fillet { .. }) { "surface.fillet" } else { "surface.chamfer" };
            let mut p = json!({"a": a, "b": b});
            if matches!(k, Surf::Fillet { .. })
                && let Some(hold) = hold_line(app, items(inputs, FILLET_HOLD))?
            {
                p["hold"] = hold;
            }
            (cmd, p)
        }
        Surf::Match { mirror, .. } => {
            let (body, faces) = body_and_faces(items(inputs, 0))?;
            // Edges in a mirror plane need no face beside them, so no target either: they can be the
            // surface's own.
            let target = match (items(inputs, 1), mirror) {
                ([], Some(_)) => None,
                ([_], _) => Some(body_and_faces(items(inputs, 1))?.0),
                _ => return Err("select the target body first".into()),
            };
            let (edge_body, edges) = body_and_edges(items(inputs, 2))?;
            if target.as_ref().is_some_and(|target| *target != edge_body) {
                return Err("pick edges of the target body".into());
            }
            let mut p = json!({"body": body, "faces": faces, "edges": edges});
            if target.is_some() || edge_body != body {
                p["target"] = json!(edge_body);
            }
            if let Some(side) = mirror {
                let picks: Vec<&Sel> = items(inputs, 2).iter().collect();
                crate::mirror_edges::send(app, made_in, inputs, &picks, side, "order", &mut p)?;
            }
            ("surface.match", p)
        }
        Surf::Morph { scale, tolerance, .. } => {
            let (body, faces) = body_and_faces(items(inputs, 0))?;
            if items(inputs, 1).len() != 1 {
                return Err("select the base reference surface".into());
            }
            let (base, base_faces) = body_and_faces(items(inputs, 1))?;
            if items(inputs, 2).len() != 1 {
                return Err("select the target reference surface".into());
            }
            let (control, control_faces) = body_and_faces(items(inputs, 2))?;
            let mut p = json!({"body": body, "faces": faces, "base": base, "control": control});
            if let Some(pt) = base_faces.first() {
                p["base_face"] = json!(pt);
            }
            if let Some(pt) = control_faces.first() {
                p["control_face"] = json!(pt);
            }
            put(&mut p, &[("scale", scale), ("tolerance", tolerance)]);
            ("surface.morph", p)
        }
        Surf::Unstitch if items(inputs, 0).iter().any(|x| matches!(x, Sel::Edge { .. })) => {
            ("surface.unstitch", unstitch_edges(app, items(inputs, 0))?)
        }
        Surf::Unstitch | Surf::ReverseNormal => {
            need(0, "a body or some of its faces")?;
            let (body, faces) = body_and_faces(items(inputs, 0))?;
            let cmd = if matches!(k, Surf::Unstitch) { "surface.unstitch" } else { "surface.reverse_normal" };
            let mut p = json!({"body": body, "faces": faces});
            // Edges an Unstitch opens that the box could not show, kept from the feature (Edit
            // Feature): on the body they were picked on, while no faces are picked instead.
            if let (Surf::Unstitch, Some(edges)) = (k, extra.get("edges"))
                && p["faces"].as_array().is_none_or(Vec::is_empty)
                && extra.get("edges_body") == Some(&p["body"])
            {
                p["edges"] = edges.clone();
            }
            (cmd, p)
        }
        Surf::Stitch { tolerance, .. } => {
            need(0, "the surfaces to stitch")?;
            let mut p = json!({});
            crate::dialogs::put_bodies_and_features(&mut p, items(inputs, 0), "bodies", "body_features", None);
            put(&mut p, &[("tolerance", tolerance)]);
            ("surface.stitch", p)
        }
        Surf::RefinedWeld => {
            let names = items(inputs, 0).body_names();
            let [a, b] = names.as_slice() else { return Err(tr!(app, "forms.weld.select_two").to_owned()) };
            // World picks identify the source features. The authored seam lives
            // in their shared component definition and applies to each instance.
            let model = app.session.world_state().map_err(|error| error.to_string())?;
            let source = |name: &str| {
                model
                    .body(name)
                    .filter(|body| body.component == app.session.active_component && body.body.is_surface())
                    .filter(|body| {
                        app.session.doc.feature(body.feature).is_some_and(|feature| {
                            matches!(&feature.kind, FeatureKind::Form { definition, operation: solidcraft_engine::doc::Operation::NewBody, .. }
                                if definition.hierarchy.is_some())
                        })
                    })
                    .map(|body| body.feature)
                    .ok_or_else(|| tr!(app, "forms.weld.select_two").to_owned())
            };
            let features = [source(a)?, source(b)?];
            if features[0] == features[1] {
                return Err(tr!(app, "forms.weld.select_two").to_owned());
            }
            ("form.refined_weld", json!({"features":features}))
        }
        Surf::Thicken { .. } => {
            let faces = inputs.iter().find(|i| i.label == THICKEN_FACES).map(|i| i.items.as_slice()).unwrap_or_default();
            if faces.is_empty() {
                need(0, "the surfaces to thicken")?;
            }
            let mut p = json!({});
            crate::dialogs::put_bodies_and_features(&mut p, items(inputs, 0), "bodies", "body_features", None);
            let faces: Vec<Value> = faces
                .iter()
                .filter_map(|x| if let Sel::Face { body, point, .. } = x { Some(json!({"face": pt(*point), "body": body})) } else { None })
                .collect();
            if !faces.is_empty() {
                p["faces"] = json!(faces);
            }
            ("surface.thicken", p)
        }
        Surf::Extend { to_object, each_other, bounds, mode, level, extend_target, by_direction, direction_flip, .. } => {
            need(0, "the edges to extend")?;
            let body =
                items(inputs, 0).iter().find_map(|x| if let Sel::Edge { body, .. } = x { Some(body.clone()) } else { None }).unwrap_or_default();
            let edges: Vec<Value> = items(inputs, 0).edge_points().into_iter().map(pt).collect();
            let mut p = json!({"body": body, "edges": edges});
            let pick_of = |label: &str| inputs.iter().find(|i| i.label == label).and_then(|i| i.items.first());
            let picked = pick_of(EXTEND_TO);
            // A plane or face kept from the feature (one the dialog can't pick); a null is one
            // Distance dropped. Distance drops a kept target, or a stored Each Other or Back to
            // Bounds.
            let kept = extra.get("up_to").is_some_and(extend_kept_target);
            let dropped = extra.get("up_to").is_some_and(extend_dropped_by_distance);
            // Back to Bounds and Each Other send their words, whatever was stored.
            match (*each_other, *to_object, picked) {
                _ if *bounds => p["up_to"] = json!("bounds"),
                (true, ..) => p["up_to"] = json!("each_other"),
                (_, true, Some(Sel::Plane { name, feature })) => p["up_to"] = json!(Sel::pick_key(name, *feature)),
                (_, true, Some(Sel::Face { body, point, .. })) => p["up_to"] = json!({"body": body, "point": pt(*point)}),
                (_, true, Some(Sel::Body { name })) => {
                    p["up_to"] = json!({"body": name});
                    // Said when it is off too: an edit that leaves it out keeps the feature's own.
                    p["extend_target"] = json!(extend_target);
                }
                (_, true, None) if kept => {}
                (_, true, _) => return Err("select the plane, face or body to extend up to first".into()),
                // A distance replaces the kept target, or the stored Each Other or Back to Bounds.
                (_, false, _) if dropped => p["up_to"] = Value::Null,
                (_, false, _) => {}
            }
            let mode = extend_sent_mode(*mode, *level, *each_other, *bounds);
            let along = extend_along(mode, *by_direction);
            if along {
                // The direction picked, else the one the feature was made with (Edit Feature).
                let d = match pick_of(EXTEND_DIRECTION) {
                    Some(pick) => crate::dialogs::picked_axis(app, pick).map(|(_, d)| d),
                    None => {
                        extra.get("direction").and_then(|v| serde_json::from_value::<[f64; 3]>(v.clone()).ok()).map(|[x, y, z]| Vec3::new(x, y, z))
                    }
                };
                let d = d.ok_or_else(|| tr!(app, "ui.split_face_direction_pick").to_owned())?;
                p["direction"] = pt(if *direction_flip { Vec3::ZERO - d } else { d });
            }
            if mode >= EXTEND_LAW {
                let edges = items(inputs, 0);
                match pick_of(EXTEND_FROM).filter(|face| !along && !left_by_its_edges(extra, edges, face)) {
                    Some(Sel::Face { body: on, point, .. }) if *on == body => p["face"] = pt(*point),
                    Some(_) => return Err(tr!(app, "ui.extend_measure_from_body").to_owned()),
                    None => {
                        if let Some(kept) = extra.get("face").filter(|_| keeps_reference_face(extra, edges)) {
                            p["face"] = kept.clone();
                        }
                    }
                }
            }
            ("surface.extend", p)
        }
        Surf::Trim { extend, stitch, direction, face_normal } => {
            let need_trim = |i: usize, message: solidcraft_ui_text::Msg| {
                if items(inputs, i).is_empty() { Err(app.tr(message).to_string()) } else { Ok(()) }
            };
            need_trim(0, msg!("ui.trim_select_surface"))?;
            let body = items(inputs, 0).body_names().into_iter().next().ok_or_else(|| tr!(app, "ui.trim_select_surface").to_string())?;
            // The points the box shows, or all the feature has while the box is as Edit Feature
            // filled it: points off every face are not shown ([`TRIM_SAVED_KEEPS`]).
            let points = |i: usize, saved: &str| -> Option<Value> {
                let picked = trim_keep_picks(items(inputs, i));
                match extra.get(saved) {
                    Some(saved) if saved.get("picks") == Some(&json!(picked)) => saved.get("points").cloned(),
                    _ => picked,
                }
            };
            let [saved_keep, saved_keep_with] = TRIM_SAVED_KEEPS;
            let mut p = Map::from_iter([
                ("body".into(), json!(body)),
                ("keep".into(), points(2, saved_keep).ok_or_else(|| tr!(app, "ui.trim_select_keep").to_string())?),
            ]);
            if let Some(other) = items(inputs, 3).body_names().into_iter().next() {
                let keep_with = points(4, saved_keep_with).ok_or_else(|| tr!(app, "ui.trim_select_other_keep").to_string())?;
                // The further surfaces of a trim of three or more, as the feature had them (a
                // surface now picked as the first other, or as the trimmed one, is not named twice).
                let more: Vec<(&Value, &Value)> =
                    match (extra.get("with_more").and_then(Value::as_array), extra.get("keep_with_more").and_then(Value::as_array)) {
                        (Some(names), Some(keeps)) => {
                            names.iter().zip(keeps).filter(|(n, _)| n.as_str().is_some_and(|n| n != other && n != body)).collect()
                        }
                        _ => Vec::new(),
                    };
                if more.is_empty() {
                    p.insert("with".into(), json!(other));
                    p.insert("keep_with".into(), keep_with);
                } else {
                    let names: Vec<Value> = std::iter::once(json!(other)).chain(more.iter().map(|(n, _)| (*n).clone())).collect();
                    let keeps: Vec<Value> = std::iter::once(keep_with).chain(more.iter().map(|(_, k)| (*k).clone())).collect();
                    p.insert("with".into(), json!(names));
                    p.insert("keep_with".into(), json!(keeps));
                }
                if *extend {
                    p.insert("extend".into(), json!(true));
                }
                if *stitch {
                    p.insert("stitch".into(), json!(true));
                }
            } else if let Some(plane) = extra.get("plane").filter(|_| items(inputs, 1).is_empty()) {
                p.insert("plane".into(), plane.clone());
            } else {
                need_trim(1, msg!("ui.trim_select_tool"))?;
                let picks = items(inputs, 1);
                let curves: Vec<String> =
                    picks.iter().filter_map(|x| if let Sel::SketchCurve { id, .. } = x { Some(id.clone()) } else { None }).collect();
                if curves.is_empty() {
                    match picks {
                        [Sel::Body { name }] => {
                            p.insert("tool".into(), json!({"body": name}));
                        }
                        [one @ (Sel::Plane { .. } | Sel::Face { .. })] => {
                            let (key, t) = tool(app, extra, Some(one))?;
                            p.insert(key.into(), t);
                        }
                        _ => return Err(tr!(app, "ui.trim_one_tool").to_string()),
                    }
                } else {
                    if curves.len() != picks.len() {
                        return Err(tr!(app, "ui.trim_one_tool").to_string());
                    }
                    let sketch = crate::dialogs::picks_sketch(app, picks, None).ok_or_else(|| tr!(app, "ui.trim_curve_sketch").to_string())?;
                    let mut c = Map::from_iter([("sketch".into(), json!(sketch)), ("curves".into(), json!(curves))]);
                    // What the dialog does not show is kept as the feature was made (Edit Feature).
                    if *face_normal {
                        c.insert("direction".into(), json!("face_normal"));
                    } else if let Some(d) = direction {
                        c.insert("direction".into(), pt(*d));
                    }
                    p.insert("curves".into(), Value::Object(c));
                }
            }
            ("surface.trim", Value::Object(p))
        }
        Surf::Untrim { holes, outer, in_place, full, kept } => {
            need(0, "the face to untrim")?;
            let st = app.session.model.state();
            // The saved face a pick still is, untrimmed the way it was (in place, or a copy).
            let saved = |body: &str, point: Vec3| {
                let on_body = *in_place && st.body(body).is_some_and(|b| b.body.is_surface());
                kept.iter().find(|k| k.body == body && k.shown == point && k.on_body == on_body)
            };
            let picks: Vec<(&str, Vec3)> = items(inputs, 0)
                .iter()
                .filter_map(|x| if let Sel::Face { body, point, .. } = x { Some((body.as_str(), *point)) } else { None })
                .collect();
            let faces: Vec<Value> =
                picks.iter().map(|&(body, point)| json!({"body": body, "point": pt(saved(body, point).map_or(point, |k| k.saved))})).collect();
            // One face as `face`, as before; several as `faces` (#34052).
            let multi = faces.len() > 1;
            let mut p = match faces.as_slice() {
                [] => return Err("pick the face to untrim".into()),
                [face] => json!({"face": face}),
                _ => json!({"faces": faces}),
            };
            match holes {
                0 => p["holes"] = json!("all"),
                1 if multi => return Err("picked holes take one face: with several faces, take away every hole or none".into()),
                1 => {
                    // With the face, in the frame it is given in.
                    let with_face = picks.first().and_then(|&(body, point)| saved(body, point)).map(|k| k.holes);
                    let given = |p: Vec3| pt(with_face.map_or(p, |m| solidcraft_engine::doc::apply_point(&m, p)));
                    let picked: Vec<Value> = items(inputs, 1).edge_points().into_iter().map(given).collect();
                    if picked.is_empty() {
                        return Err("pick edges of the holes to remove".into());
                    }
                    p["holes"] = json!(picked);
                }
                _ => p["holes"] = json!([]),
            }
            if *outer {
                p["outer"] = if *full { json!("full") } else { json!(true) };
            }
            if *in_place {
                p["in_place"] = json!(true);
            }
            ("surface.untrim", p)
        }
        Surf::OffsetCurve(o) => crate::dialogs_offset_curve::command(app, o, inputs)?,
        Surf::Helix(o) => crate::dialogs_helix::command(app, o, inputs)?,
        Surf::Midsurface(o) => crate::dialogs_midsurface::command(o, inputs)?,
        Surf::SplitFace { direction, keep_direction } => {
            if extra.contains_key(SPLIT_MISSING_TARGET) {
                return Err(tr!(app, "ui.split_face_missing_target").to_string());
            }
            need(0, "the faces to split")?;
            // The faces and their bodies are filled in below, after the kept values.
            let mut p = json!({});
            let picks = items(inputs, SPLIT_TOOL);
            // A fixed plane Edit Feature kept stands until something else is picked.
            let saved = extra.get("plane").filter(|_| picks.is_empty());
            if saved.is_none() {
                need(SPLIT_TOOL, "the splitting tool")?;
            }
            // The direction picked, else the saved one while it is kept (Edit Feature).
            let along = match items(inputs, SPLIT_DIRECTION).first() {
                // `picked_axis`: a part's origin axis picked by its Browser row while its Origin
                // folder is off is an axis too (#29270).
                Some(x) => Some(crate::dialogs::picked_axis(app, x).ok_or_else(|| app.tr("ui.split_face_direction_pick").to_string())?.1),
                None => direction.filter(|_| *keep_direction),
            };
            // A sketch: its curves divide the faces (#17555), or the 3D curves picked (#22414).
            match tool_sketch(app, picks) {
                Some(sketch) => {
                    // Curves of one sketch, and nothing else.
                    let first = picks.first().and_then(pick_sketch);
                    if first.is_none() || picks.iter().any(|x| pick_sketch(x) != first) {
                        return Err(app.tr("ui.split_face_one_tool").to_string());
                    }
                    // A curve saved in the split but since deleted: never the sketch's other curves.
                    if split_curve_gone(app, sketch, picks) {
                        return Err(app.tr("ui.split_face_curve_gone").to_string());
                    }
                    p["sketch"] = json!(sketch);
                    let wires = split_wires(app, sketch, picks);
                    if wires.is_empty() {
                        // A split that is edited keeps the `loops` it was made with.
                        if !extra.contains_key("loops") {
                            p["loops"] = json!(true);
                        }
                    } else if wires.len() != picks.len() {
                        return Err(app.tr("ui.split_face_mixed_curves").to_string());
                    } else {
                        // A split saved with every 3D curve of its sketch (none named) keeps
                        // that while the picks are those curves.
                        let every = extra.get("wires").is_some_and(|w| w.as_array().is_some_and(Vec::is_empty));
                        if !(every && same_set(&wires, &every_split_wire(app, sketch))) {
                            p["wires"] = json!(wires);
                        }
                    }
                    if let Some(d) = along {
                        p["direction"] = pt(d);
                    }
                }
                None => {
                    if picks.len() > 1 {
                        return Err(app.tr("ui.split_face_one_tool").to_string());
                    }
                    // A plane or a face cuts along itself: a direction picked has nothing to sweep.
                    if !items(inputs, SPLIT_DIRECTION).is_empty() {
                        return Err(app.tr("ui.split_face_direction_needs_curves").to_string());
                    }
                    match saved {
                        Some(plane) => p["plane"] = plane.clone(),
                        None => {
                            let (key, t) = tool(app, extra, picks.first())?;
                            p[key] = t;
                        }
                    }
                }
            }
            ("solid.split_face", p)
        }
    };
    k.fill_simple_params(&mut p);
    if let Surf::Fillet { radius, .. } = k
        && p.get("hold").is_some()
        && let Value::Object(m) = &mut p
    {
        // Radius and Type are not shown beside a hold line. The radius is kept for when the line is
        // taken away, but one that is no length is left out: it cannot be seen to be put right.
        m.remove("type");
        if app.session.doc.eval(radius, ValueKind::Length).is_err() {
            m.remove("radius");
        }
    }
    if let Value::Object(m) = &mut p {
        // A ruled surface's kept direction is used above, or dropped with its mode.
        // The Component name goes with New Component only (`dialogs_new_component::apply`).
        // A kept plane is sent above, and only while nothing else is picked in its place.
        // An Unstitch's kept edges are sent above, and only on their body with no faces picked.
        // A distance saved beside Extend's "bounds" goes with Back to Bounds only.
        let off_bounds = matches!(k, Surf::Extend { bounds: false, .. });
        // An extension's kept direction and face to measure from are sent above, where they apply.
        let replaced = |k: &str| {
            (k == "distance" && off_bounds)
                || (k == "plane" && matches!(cmd, "solid.split_face" | "surface.trim"))
                || (matches!(k, "edges" | "edges_body") && cmd == "surface.unstitch")
                || (matches!(k, "direction" | "face") && cmd == "surface.extend")
        };
        for (k, v) in extra.iter().filter(|(k, _)| {
            !(cmd == "surface.ruled" && k.as_str() == "direction")
                && k.as_str() != crate::dialogs_new_component::NAME
                && k.as_str() != KEPT_TOOL
                && k.as_str() != KEPT_FACE_EDGES
                && !TRIM_SAVED_KEEPS.contains(&k.as_str())
                && !replaced(k)
        }) {
            m.entry(k.clone()).or_insert_with(|| v.clone());
        }
        // Hidden for one face alone, Corners and the tolerance neither stop it nor change what the
        // feature has saved: a redefine that names neither keeps them.
        if let Surf::Offset { chain, .. } = k
            && !offset_joins(*chain, inputs)
        {
            m.remove("corners");
            m.remove("tolerance");
        }
    }
    if matches!(k, Surf::SplitFace { .. }) {
        let picks = items(inputs, 0)
            .iter()
            .filter_map(|pick| match pick {
                Sel::Face { body, point, .. } => Some((body.as_str(), pt(*point))),
                _ => None,
            })
            .collect::<Vec<_>>();
        let Some((first_body, _)) = picks.first() else {
            return Err("select the faces to split first".into());
        };
        p["faces"] = json!(picks.iter().map(|(_, point)| point).collect::<Vec<_>>());
        if picks.iter().all(|(body, _)| body == first_body) {
            p["body"] = json!(first_body);
        } else {
            p["face_bodies"] = json!(picks.iter().map(|(body, _)| body).collect::<Vec<_>>());
        }
    }
    Ok(vec![(cmd.to_string(), p)])
}

/// What Edit Feature keeps of a Trim whose points to keep are not all on a face, for the trimmed
/// sheet and for the first other one: `picks`, what its box shows of them, and `points`, all of
/// them. Sent back until the box changes ([`drop_changed_trim_keeps`]); never command fields
/// themselves.
const TRIM_SAVED_KEEPS: [&str; 2] = ["saved_keep_points", "saved_keep_with_points"];

/// Called after a change to a dialog's picks: a Trim box to keep that no longer shows what Edit
/// Feature filled it with loses its saved points for good, so taking the new pick out again does
/// not bring them back. The other box keeps its own.
pub(crate) fn drop_changed_trim_keeps(kind: &Kind, inputs: &[SelInput], extra: &mut Map<String, Value>) {
    if !matches!(kind, Kind::Surface(Surf::Trim { .. })) {
        return;
    }
    for (i, key) in [2, 4].into_iter().zip(TRIM_SAVED_KEEPS) {
        if extra.get(key).is_some_and(|saved| saved.get("picks") != Some(&json!(trim_keep_picks(items(inputs, i))))) {
            extra.remove(key);
        }
    }
}

/// The points of the faces picked for Trim to keep, as `keep` takes them: one point keeps its side,
/// several the regions they pick.
fn trim_keep_picks(picks: &[Sel]) -> Option<Value> {
    one_or_list(picks.iter().filter_map(|x| if let Sel::Face { point, .. } = x { Some(pt(*point)) } else { None }).collect())
}

/// `points` as a command takes them: one by itself, several as a list.
fn one_or_list(points: Vec<Value>) -> Option<Value> {
    match points.as_slice() {
        [] => None,
        [one] => Some(one.clone()),
        _ => Some(json!(points)),
    }
}

/// A tool as a selection again: a plane, the face the feature named (`name`), which a change
/// before the feature may have moved off the stored point (#38548), else the face at that point, on
/// the tool's own body when that has one there. `saved` places the stored point where it is shown.
fn tool_sel(app: &SolveApp, plane: &PlaneRef, tool: Option<&FaceAt>, name: Option<&String>, saved: &Mat) -> Option<Sel> {
    use crate::dialogs::{face_sel_shown, face_sel_shown_on, plane_sel, tool_face_refill};
    let s = &app.session;
    match (tool, name.filter(|name| !name.is_empty())) {
        (Some(t), Some(name)) => tool_face_refill(s, t.body.as_ref(), name, t.point.0, Some(saved)),
        (Some(t), None) => {
            let at = solidcraft_engine::doc::apply_point(saved, t.point.0);
            face_sel_shown_on(s, t.body.as_ref(), at).or_else(|| face_sel_shown(s, at))
        }
        (None, _) => plane_sel(s, plane),
    }
}

/// The frame body `name` is shown in, with the moves not captured yet; `frame` (the feature's
/// component's) when no body has that name.
pub(crate) fn shown_frame(s: &solidcraft_engine::Session, name: &str, frame: &Mat) -> Mat {
    let frames = s.placed_document().body_frames_with_source(&s.model.state());
    let found = frames.iter().find(|(world, ..)| world == name).or_else(|| frames.iter().find(|(_, source, ..)| source == name));
    found.map_or(*frame, |(.., m)| *m)
}

/// The frame body `name`'s own points are kept in, to where it is shown (with moves not captured
/// yet, as `frame` has them); `frame` (the feature's component's) when no body has that name.
fn body_frame(s: &solidcraft_engine::Session, name: &str, frame: &Mat) -> Mat {
    let st = s.model.state();
    s.placed_document().body_frames(&st).into_iter().find(|(world, ..)| world == name).map_or(*frame, |(.., m)| m)
}

/// The dialog for editing the Untrim `f`, its faces and holes on the bodies where they are shown
/// now, wherever they were picked. Every face or none: one not found again leaves the box empty, to
/// be picked again, rather than an edit that quietly drops it.
/// `frame` maps the feature's component frame to the world.
pub fn untrim_for_feature(app: &SolveApp, f: &solidcraft_engine::doc::Feature, frame: &Mat) -> Option<(Kind, Vec<SelInput>, Map<String, Value>)> {
    use solidcraft_engine::doc::{IDENTITY, apply_point, mat_inverse, mat_mul};
    let FeatureKind::SurfaceUntrim { holes, outer, full, in_place, .. } = &f.kind else { return None };
    let s = &app.session;
    let st = s.model.state();
    let placed = s.placed_document().body_frames(&st);
    let world = crate::open_meshing::session_world(s);
    // Each face with the way from its saved frame to where its body is shown.
    let found = || -> Option<Vec<(Sel, UntrimKept, Mat)>> {
        let faces = solidcraft_engine::doc::untrim_faces_now(&s.doc, &st, f);
        let show = |(face, now): (solidcraft_engine::doc::UntrimFace, Vec3)| {
            // Only ever on the face's own body: a body that is gone finds nothing.
            let name: &str = face.body.as_ref();
            let drawn = world.body(name)?;
            let own = st.body(name)?;
            let to_world = placed.iter().find(|(world, ..)| world == name).map_or(IDENTITY, |(.., m)| *m);
            let on_body = *in_place && own.body.is_surface();
            // From the body as modelled to the frame the pick is kept in, as the evaluation reads it:
            // the body's own where the pick is kept on it (#41126).
            let on_source = face.picks_on_bodies && !on_body;
            let read_in = if face.shown_pick && !on_source && !on_body {
                solidcraft_engine::doc::shown_in_frame(&s.doc, f.component, own).ok()?
            } else {
                IDENTITY
            };
            let on_model = mat_inverse(&read_in)?;
            let at = apply_point(&on_model, now);
            let shown = apply_point(&to_world, at);
            let index = solidcraft_engine::doc::appearance::face_index_at(drawn, shown)?;
            // The command takes a pick kept on its body where the body is shown from the component's
            // first placement.
            let given = if on_body {
                to_world
            } else if on_source {
                let first = s.placed_document().component_transform(f.component);
                mat_mul(frame, &mat_mul(&mat_inverse(&first)?, &to_world))
            } else {
                *frame
            };
            let kept = UntrimKept {
                body: name.to_string(),
                shown,
                on_body,
                saved: apply_point(&given, face.point.0),
                holes: mat_mul(&given, &mat_mul(&read_in, &mat_inverse(&to_world)?)),
            };
            Some((Sel::Face { body: name.to_string(), index, point: shown }, kept, mat_mul(&to_world, &on_model)))
        };
        faces.into_iter().map(show).collect()
    };
    let found = found().unwrap_or_default();
    let (index, picked) = match holes {
        None => (0, Vec::new()),
        Some(points) if points.is_empty() => (2, Vec::new()),
        // The holes are the one face's, on its body and in its frame.
        Some(points) => {
            let edge = |p: &Position| match found.first() {
                Some((_, face, to_shown)) => crate::dialogs::nearest_edge_shown_on(s, &face.body, apply_point(to_shown, p.0)),
                None => crate::dialogs::edge_sel(s, p.0),
            };
            (1, points.iter().filter_map(edge).collect())
        }
    };
    let (faces, kept): (Vec<Sel>, Vec<UntrimKept>) = found.into_iter().map(|(sel, kept, _)| (sel, kept)).unzip();
    let k = Surf::Untrim { holes: index, outer: *outer, in_place: *in_place, full: *full, kept };
    let mut ins = inputs(&k);
    for (input, picks) in ins.iter_mut().zip([faces, picked]) {
        input.items = picks;
    }
    Some((Kind::Surface(k), ins, Map::new()))
}

/// `kind` with an extension's picks where their edges are in the model the window shows, before the
/// feature: the stored points are where the edges were picked, which a change before it may have
/// left on no edge or on another one (#38231).
pub fn with_picks_now(s: &solidcraft_engine::Session, kind: &FeatureKind, edge_names: &[String]) -> FeatureKind {
    let mut kind = kind.clone();
    if let FeatureKind::SurfaceExtend { body, edges, picks_on_bodies: true, .. } = &mut kind
        && let Some(sheet) = s.model.state().body(body)
    {
        *edges = solidcraft_engine::doc::extend_picks_now(sheet, edge_names, edges);
    }
    kind
}

/// End an edited surface's mirrored edges: the Mirror Plane input with the planes picked for them,
/// which each edge keeps its own of until they are changed.
fn open_mirrors(k: &mut Surf, inputs: &mut Vec<SelInput>, planes: Vec<Sel>) {
    let sides: Vec<&mut crate::mirror_edges::Side> = match k {
        Surf::Boundary { mirrors, .. } | Surf::Patch { mirrors, .. } => mirrors.iter_mut().map(|m| &mut m.side).collect(),
        Surf::Match { mirror, .. } => mirror.iter_mut().collect(),
        _ => return,
    };
    if sides.is_empty() {
        return;
    }
    for side in sides {
        crate::mirror_edges::opened(side, &planes);
    }
    crate::mirror_edges::restore_input(inputs, planes);
}

/// The dialog for editing a surface feature.
/// `frame` maps the frame of the feature's component, `component`, to the world, for an axis stored
/// as a line.
pub fn for_feature(
    app: &SolveApp,
    kind: &FeatureKind,
    component: u64,
    frame: &Mat,
    face_names: &[String],
) -> Option<(Kind, Vec<SelInput>, Map<String, Value>)> {
    let s = &app.session;
    let edge = |p: &solidcraft_engine::doc::Position| crate::dialogs::edge_sel(s, p.0);
    // An edge kept on `body`, in its frame: not one of another body that lies at that point in its own.
    let edge_on = |body: &str, p: &solidcraft_engine::doc::Position| crate::dialogs::edge_sel_on(s, Some(body), p.0);
    // Stored values the dialog shows no box for, sent back unchanged on OK.
    let mut kept = Map::new();
    // A stored point is in the feature's component; the command takes it where it is shown.
    let shown = |p: &solidcraft_engine::doc::Position| pt(solidcraft_engine::doc::apply_point(frame, p.0));
    // The planes picked for the edges in a mirror plane, where the surface has any (#40202).
    let mut mirror_planes: Vec<Sel> = Vec::new();
    let (mut k, fill): (Surf, Vec<Vec<Sel>>) = match kind {
        FeatureKind::SurfaceMidsurface { .. } => {
            // The options hold every stored value, for Find Pairs and for OK.
            let (o, ins) = crate::dialogs_midsurface::for_feature(kind)?;
            return Some((Kind::Surface(Surf::Midsurface(o)), ins, kept));
        }
        FeatureKind::SurfaceRevolve { sketch, profiles, curves, axis, angle, angle2, symmetric, .. } => {
            let (pick, stored) = match axis {
                AxisRef::World { axis: name } => match crate::dialogs::placed_world_axis(frame, axis) {
                    Some(line) => (None, Some(line)),
                    None => (Some(Sel::Axis { name: name.to_ascii_uppercase(), feature: None }), None),
                },
                AxisRef::SketchAxis { axis } => (Some(Sel::Axis { name: axis.to_ascii_lowercase(), feature: None }), None),
                AxisRef::SketchLine { curve, sketch: Some(owner) } => (Some(crate::selection::curve_pick(curve, *owner, s.active_sketch)), None),
                AxisRef::SketchLine { curve, sketch: None } => (Some(crate::selection::curve_pick(curve, sketch.0, s.active_sketch)), None),
                // By its id, under the name it has now (#28953).
                AxisRef::Construction { feature } => (s.doc.feature(feature.0).map(solidcraft_engine::browser_find::construction_sel), None),
                AxisRef::Line { origin, dir } => (None, Some(crate::dialogs::line_axis_value(s, frame, origin, dir.0))),
                // An edge or face that is gone stays the reference until another is picked.
                AxisRef::Model { geo } => match crate::dialogs::model_axis_sel(s, geo) {
                    Some(pick) => (Some(pick), None),
                    None => (None, serde_json::to_value(geo).ok()),
                },
            };
            let mut extra = Map::new();
            if let Some(a2) = angle2 {
                extra.insert("angle2".into(), json!(a2));
            }
            let k = Surf::Revolve { angle: angle.to_string(), symmetric: *symmetric, axis: stored };
            let mut ins = inputs(&k);
            for (inp, items) in ins.iter_mut().zip([sheet_sels(app, sketch.0, profiles.as_ref(), curves), pick.into_iter().collect()]) {
                inp.items = items;
            }
            return Some((Kind::Surface(k), ins, extra));
        }
        FeatureKind::SurfaceSweep {
            sketch,
            profiles,
            curves,
            path_sketch,
            path,
            path_body,
            path_edges,
            orientation,
            twist,
            scale,
            rails,
            rail_fit,
            ..
        } => {
            let (opts, direction) = crate::dialogs_sweep::SweepOpts::of(orientation, twist, scale, *rail_fit, frame);
            let mut sweep_rails = crate::dialogs_sweep::rail_sels(rails, s.active_sketch).into_iter();
            (
                Surf::Sweep(opts),
                vec![
                    sheet_sels(app, sketch.0, profiles.as_ref(), curves),
                    // The path is a chain of a body's edges or the curves of a sketch (#2216).
                    // A body's edge is looked for on the body the path was picked on (#2216).
                    match path_body {
                        Some(body) => path_edges.iter().filter_map(|p| crate::dialogs::edge_sel_on(s, Some(body.0.as_str()), p.0)).collect(),
                        None => path.iter().map(|id| crate::selection::curve_pick(id, path_sketch.0, s.active_sketch)).collect(),
                    },
                    direction.into_iter().collect(),
                    sweep_rails.next().unwrap_or_default(),
                    sweep_rails.next().unwrap_or_default(),
                    crate::dialogs_sweep::face_sels(s, orientation, frame, face_names),
                ],
            )
        }
        FeatureKind::SurfaceBlend { from, to, continuity, bulge, align, seam, stitch } => {
            let k = Surf::Blend { continuity: *continuity, bulge: *bulge, stitch: *stitch };
            // The align points come back as picks where both are still on a face or a vertex.
            let aligned: Vec<Sel> = align.iter().flatten().filter_map(|p| crate::dialogs::face_sel(s, p.0)).collect();
            // What the dialog does not show is kept as it was: the seams, and align points that
            // are not on the model any more.
            let mut extra = Map::new();
            let kept_align = if aligned.len() == 2 { &None } else { align };
            for (key, points) in [("align", kept_align), ("seam", seam)] {
                if let Some([p, q]) = points {
                    extra.insert(key.into(), json!([shown(p), shown(q)]));
                }
            }
            let mut ins = inputs(&k);
            for (inp, side) in ins.iter_mut().zip([from, to]) {
                inp.items = side.edges.iter().filter_map(edge).collect();
            }
            if let (2, Some(inp)) = (aligned.len(), ins.get_mut(2)) {
                inp.items = aligned;
            }
            return Some((Kind::Surface(k), ins, extra));
        }
        FeatureKind::SurfaceBoundary { sketch, curves, orders, crown, samples, .. } => {
            let first = orders.first().copied().unwrap_or(Continuity::G1);
            let offered = boundary_form_orders(true).contains(&first);
            // What the dialog does not show is kept as it was: the stations, and orders that differ
            // from side to side or that the loop patch does not build.
            let mut extra = Map::new();
            if *samples != solidcraft_engine::doc::BOUNDARY_SAMPLES {
                extra.insert("samples".into(), json!(samples));
            }
            if !offered || orders.iter().any(|o| *o != first) {
                extra.insert("continuity".into(), json!(orders.iter().map(|o| o.as_str()).collect::<Vec<_>>()));
            }
            let k = Surf::Boundary {
                continuity: if offered { first } else { Continuity::G1 },
                crown: *crown,
                join: false,
                curves: Vec::new(),
                mirrors: Vec::new(),
            };
            let mut ins = inputs(&k);
            if let Some(inp) = ins.first_mut() {
                inp.items = curves.iter().map(|id| crate::selection::curve_pick(id, sketch.0, s.active_sketch)).collect();
            }
            return Some((Kind::Surface(k), ins, extra));
        }
        FeatureKind::SurfaceNetwork { u, v, operation, .. } => {
            // A network with a point for a side has nothing to pick it with here.
            if u.iter().chain(v).any(|c| c.point.is_some()) {
                return None;
            }
            // The Continuity row shows the first edge curve's; a curve that differs from it, or has a
            // tangent strength, keeps its own on its edges (#24168).
            // A curve in a mirror plane has neither.
            let g = u.iter().chain(v).find(|c| c.body.is_some() && c.mirror.is_none()).map_or(Continuity::G0, |c| c.continuity);
            let mut settings = Vec::new();
            let mut mirrors = Vec::new();
            let mut fill = Vec::with_capacity(2);
            for (input, list) in [u, v].into_iter().enumerate() {
                let mut picks: Vec<Sel> = Vec::new();
                for c in list {
                    let first = picks.len();
                    picks.extend(c.curves.iter().map(|id| match c.sketch {
                        Some(k) => crate::selection::curve_pick(id, k.0, s.active_sketch),
                        None => Sel::SketchCurve { id: id.clone(), sketch: None },
                    }));
                    let edges: Vec<Sel> = c.edges.iter().filter_map(edge).collect();
                    let strength = c.strength.as_ref().map(|e| e.as_str().to_string());
                    if c.body.is_some() && c.mirror.is_none() {
                        settings.extend(crate::boundary_curves::restored(input, &edges, c.continuity, g, strength.clone()));
                    }
                    picks.extend(edges);
                    if let Some(saved) = &c.mirror {
                        let side = crate::mirror_edges::restored(s, saved, (component, frame), &mut mirror_planes)?;
                        let held: Vec<&Sel> = picks.iter().skip(first).collect();
                        crate::mirror_edges::set(&mut mirrors, input, &held, Some((strength.unwrap_or_default(), side)));
                    }
                }
                fill.push(picks);
            }
            let join = *operation == solidcraft_engine::doc::Operation::Join;
            (Surf::Boundary { continuity: g, crown: 0.0, join, curves: settings, mirrors }, fill)
        }
        FeatureKind::SurfaceLoft {
            sections,
            rails,
            rail_fit,
            continuity,
            crown,
            adapt_guide,
            guide_alignment,
            centerline,
            merge_tangent,
            connectors,
            leave,
            sampled_sections,
            keep_between,
            ..
        } => {
            // What the dialog does not show is kept as it was: a loft saved before #32055 sampling
            // its 3D sketch sections (so an edit, a rename too, leaves its surface as it was), and
            // the connectors and end leaves the canvas handles edit (#16528). Each end's continuity
            // (#20545) and crown are the dialog's own.
            if *sampled_sections {
                kept.insert("sampled_sections".into(), json!(true));
            }
            crate::loft_handles::restore(&mut kept, connectors, leave);
            let picked: Vec<Sel> = sections
                .iter()
                .flat_map(|sec| {
                    if let Some(body) = &sec.body {
                        sec.edges.iter().filter_map(|p| crate::dialogs::edge_sel_on(&app.session, Some(body), p.0)).collect()
                    } else {
                        // Neither profiles nor curves: the section is the whole sketch.
                        let whole = sec.curves.is_empty().then_some(&ProfileSel::All);
                        sheet_sels(app, sec.sketch.0, sec.profiles.as_ref().or(whole), &sec.curves)
                    }
                })
                .collect();
            // A centerline is picked in the first rail row, as the rail type says (#7754).
            let rail_rows = centerline.as_ref().map_or(rails.as_slice(), std::slice::from_ref);
            let fill = std::iter::once(picked).chain(crate::dialogs_sweep::rail_sels(rail_rows, s.active_sketch)).collect();
            let rail_type = crate::dialogs_sweep::rail_type_index(centerline.is_some());
            let stored = sections.iter().filter_map(|sec| StoredSection::of(app, sec)).collect();
            (
                Surf::Loft {
                    rail_fit: crate::dialogs_sweep::rail_fit_index(*rail_fit),
                    rail_type,
                    merge_tangent: *merge_tangent,
                    continuity: *continuity,
                    crown: *crown,
                    adapt_guide: *adapt_guide,
                    guide_alignment: *guide_alignment,
                    keep_between: *keep_between,
                    stored,
                },
                fill,
            )
        }
        FeatureKind::SurfaceExtrude { sketch, profiles, curves, extent, to_next, .. } => {
            let sels = sheet_sels(app, sketch.0, profiles.as_ref(), curves);
            let direction = match extent.direction {
                Direction::Positive => 0,
                Direction::Symmetric => 1,
                Direction::Negative => 2,
            };
            let k = Surf::Extrude {
                // To Next saves no length: Distance, if chosen instead, starts at the usual one.
                distance: if *to_next { crate::dialogs::length_default(&app.session, "10") } else { extent.distance.to_string() },
                direction,
                to_object: extent.to.is_some(),
                to_next: *to_next,
                to_offset: extent.to_offset.as_deref().map(str::to_string).unwrap_or_default(),
                taper: extent.taper.as_deref().map(str::to_string).unwrap_or_else(|| "0 deg".into()),
                taper_present: extent.taper.is_some(),
                start: extent.start_offset.as_deref().map(str::to_string).unwrap_or_default(),
                offset_start: extent.start_offset.is_some() && extent.from.is_none(),
            };
            let mut ins = inputs(&k);
            if let Some(input) = ins.first_mut() {
                input.items = sels;
            }
            if let Some(to) = extent.to {
                let mut active = 0;
                crate::dialogs::set_to_object(&mut ins, &mut active, true);
                if let Some(input) = ins.iter_mut().find(|i| i.label == "To Object") {
                    // The face where the part is shown; with none there, the point itself.
                    let point = solidcraft_engine::doc::apply_point(frame, to.0);
                    input.items = vec![crate::dialogs::face_sel_shown(s, point).unwrap_or(Sel::Vertex { body: String::new(), point })];
                }
            }
            // From Object comes back as Extrude's does: a plane or construction point as itself,
            // else the stored point, where it is shown.
            if let Some(from) = extent.from {
                let mut active = 0;
                crate::dialogs::set_object(&mut ins, &mut active, FROM_OBJECT, true);
                if let Some(input) = ins.iter_mut().find(|i| i.label == FROM_OBJECT) {
                    let pick = extent.from_ref.as_ref().and_then(|r| crate::dialogs::reference_pick(s, r));
                    input.items =
                        vec![pick.unwrap_or(Sel::Vertex { body: String::new(), point: solidcraft_engine::doc::apply_point(frame, from.0) })];
                }
            }
            // A symmetric extrude keeps the reading it was made with; a one-sided one made
            // symmetric here takes a new one's (timeline.redefine fills it in either way).
            let mut extra = Map::new();
            if extent.direction == Direction::Symmetric {
                extra.insert("convention".into(), json!(extent.convention));
            }
            // A corner rule the taper was given (the command takes one) stays with it.
            if let Some(corner) = extent.corner {
                extra.insert("corner".into(), json!(corner));
            }
            return Some((Kind::Surface(k), ins, extra));
        }
        FeatureKind::Patch { sketch, profiles, profiles_3d, loops_3d, spatial_loops, edges, crown, continuity, points, .. } => {
            let mut sels: Vec<Sel> = edges.iter().filter_map(edge).collect();
            let mut loops = Vec::new();
            let mut loop_gone = None;
            if let Some(sk) = sketch {
                let st = crate::open_meshing::session_world(s);
                if let Some(ss) = st.sketch(sk.0) {
                    // The sketch-plane profiles it took (#35243), then the curves of its 3D loops (#16186).
                    sels.extend(crate::dialogs::profile_indices(ss, profiles).into_iter().map(|index| Sel::Profile { sketch: sk.0, index }));
                    for found in solidcraft_engine::doc::patch_loops(ss, profiles_3d, loops_3d) {
                        if let Some((i, p)) = found.and_then(|i| Some((i, ss.profiles_3d.get(i)?))) {
                            sels.extend(p.outer_curves.iter().map(|id| crate::selection::curve_pick(id, sk.0, s.active_sketch)));
                            loops.push((sk.0, i, p.outer_curves.clone()));
                        } else {
                            loop_gone = Some(sk.0);
                        }
                    }
                    // Then those that lie in no plane, saved by their curves (#34059).
                    if !spatial_loops.is_empty() {
                        let listed = ss.closed_3d_loops();
                        for ids in spatial_loops {
                            if let Some((i, l)) = listed.made_of(ids).filter(|(_, l)| l.whole()) {
                                sels.extend(l.curves().iter().map(|id| crate::selection::curve_pick(id, sk.0, s.active_sketch)));
                                loops.push((sk.0, i, l.curves().to_vec()));
                            } else {
                                loop_gone = Some(sk.0);
                            }
                        }
                    }
                }
            }
            // An edge with a continuity of its own comes back on the pick it was made from. What
            // the dialog does not show is kept as it was: an edge continuity whose
            // edge is not among the picks any more, and points that are not on a face any more.
            let through: Vec<Sel> = points.iter().filter_map(|p| crate::dialogs::face_sel(s, p.0)).collect();
            let mut extra = Map::new();
            let mut own = Vec::new();
            let mut mirrors = Vec::new();
            let mut lost = false;
            for e in &continuity.edges {
                // Both are kept in the frame of the feature's component; the pick is where it is shown.
                let picked = edges.iter().position(|p| p.0 == e.edge.0).and_then(|k| sels.get(k)).and_then(|x| match x {
                    Sel::Edge { body, point, .. } => Some((x, body, *point)),
                    _ => None,
                });
                match (picked, &e.mirror) {
                    (Some((x, ..)), Some(saved)) => {
                        let side = crate::mirror_edges::restored(s, saved, (component, frame), &mut mirror_planes)?;
                        crate::mirror_edges::set(&mut mirrors, 0, &[x], Some((String::new(), side)));
                    }
                    (Some((_, body, point)), None) => own.push(PatchEdge { body: body.clone(), point, g: e.g }),
                    (None, _) => lost = true,
                }
            }
            if lost {
                // The command can't be sent a saved mirror plane as it is stored.
                if continuity.edges.iter().any(|e| e.mirror.is_some()) {
                    return None;
                }
                let mut moved = continuity.clone();
                for e in &mut moved.edges {
                    e.edge.0 = solidcraft_engine::doc::apply_point(frame, e.edge.0);
                }
                extra.insert("continuity".into(), serde_json::to_value(moved).unwrap_or(Value::Null));
                own.clear();
            }
            if through.len() != points.len() {
                extra.insert("points".into(), json!(points.iter().map(&shown).collect::<Vec<_>>()));
            }
            let lost = loop_gone.map(|sketch| (sketch, sels.clone()));
            let mut k = Surf::Patch { continuity: continuity.all, crown: *crown, edges: own, mirrors, loops, lost };
            let mut ins = inputs(&k);
            for (input, picks) in ins.iter_mut().zip([sels, through]) {
                input.items = picks;
            }
            open_mirrors(&mut k, &mut ins, mirror_planes);
            return Some((Kind::Surface(k), ins, extra));
        }
        FeatureKind::SurfaceOffset { faces, body, tolerance, .. } => {
            // The box emptied goes back to the default: named, or the edit keeps the saved value.
            if tolerance.is_some() {
                kept.insert("tolerance".into(), Value::Null);
            }
            let on = body.as_ref().map(|b| b.as_ref());
            (Surf::simple_restore(kind)?, vec![faces.iter().filter_map(|p| crate::dialogs::saved_face_sel(s, on, p.0)).collect()])
        }
        FeatureKind::SurfaceRuled { body, edges, distance, mode, angle, direction, flip, corners, face, picks_on_bodies, .. } => {
            let k = Surf::Ruled {
                distance: distance.to_string(),
                mode: match mode {
                    RuledMode::Normal => 0,
                    RuledMode::Tangent => 1,
                    RuledMode::Angle => 2,
                    RuledMode::Direction => 3,
                },
                angle: angle.as_deref().map(str::to_string).unwrap_or_else(|| "5 deg".into()),
                flip: *flip,
                round: *corners == RuledCorners::Round,
            };
            let mut ins = inputs(&k);
            let fill = [
                edges.iter().filter_map(|p| if *picks_on_bodies { edge_on(body, p) } else { edge(p) }).collect(),
                face.and_then(|p| crate::dialogs::saved_face_sel(s, Some(body.as_ref()), p.0)).into_iter().collect(),
            ];
            for (inp, items) in ins.iter_mut().zip(fill) {
                inp.items = items;
            }
            let mut extra = Map::new();
            // Stored in the feature's component, as a kept point is; the command takes it as shown.
            if let Some(d) = direction {
                extra.insert("direction".into(), pt(solidcraft_engine::doc::apply_vector(frame, d.0)));
            }
            return Some((Kind::Surface(k), ins, extra));
        }
        FeatureKind::SurfaceFair { body, faces, .. } | FeatureKind::SurfaceMatch { body, faces, .. } => {
            let source = if faces.is_empty() {
                vec![Sel::Body { name: body.to_string() }]
            } else {
                // Every saved face must come back on its body: a partial set would redefine the feature.
                faces.iter().map(|p| crate::dialogs::face_sel_on(s, Some(body.as_ref()), p.0)).collect::<Option<Vec<_>>>()?
            };
            let mut fill = vec![source];
            let mut k = Surf::simple_restore(kind)?;
            if let FeatureKind::SurfaceMatch { target, edges, mirror, .. } = kind {
                // Edges of the surface itself were matched with no target.
                fill.push(if target == body && mirror.is_some() { Vec::new() } else { vec![Sel::Body { name: target.to_string() }] });
                fill.push(edges.iter().map(|p| crate::dialogs::edge_sel_on(s, Some(target.as_ref()), p.0)).collect::<Option<Vec<_>>>()?);
                if let (Surf::Match { mirror: side, .. }, Some(saved)) = (&mut k, mirror) {
                    // Its plane is kept on the body, wherever the target is.
                    let kept = shown_frame(s, body.as_ref(), frame);
                    *side = Some(crate::mirror_edges::restored(s, saved, (component, &kept), &mut mirror_planes)?);
                }
            }
            (k, fill)
        }
        FeatureKind::SurfaceFillet { a, b, picks_on_bodies, .. } | FeatureKind::SurfaceChamfer { a, b, picks_on_bodies, .. } => {
            // Each face comes back at its saved point, on its own body: the point is also the
            // side that is kept. It is looked up where it is shown, a move not captured yet
            // included, as Trim's points to keep are.
            let st = s.model.state();
            let frames = s.placed_document().body_frames_with_source(&st);
            let shown_in = |f: &FaceAt| {
                let name: &str = f.body.as_ref();
                let found = frames.iter().find(|(world, ..)| world == name).or_else(|| frames.iter().find(|(_, own, ..)| own == name));
                found.map_or(*frame, |(.., m)| *m)
            };
            let faces = |[of_a, of_b]: [Mat; 2]| -> Option<Vec<Vec<Sel>>> {
                let face =
                    |f: &FaceAt, m: &Mat| crate::dialogs::face_sel_shown_on(s, f.body.as_ref(), solidcraft_engine::doc::apply_point(m, f.point.0));
                Some(vec![vec![face(a, &of_a)?], vec![face(b, &of_b)?]])
            };
            let mut fill = if *picks_on_bodies {
                faces([shown_in(a), shown_in(b)])?
            } else {
                // Saved before #37978, both points are read in the frame of the first surface.
                // Where they miss their faces there, they are shown where they were picked, in
                // the feature's component, so that OK puts the round there.
                let a_solid = st.body(a.body.as_ref()).is_some_and(|m| !m.body.is_surface());
                faces([shown_in(if a_solid { b } else { a }); 2]).or_else(|| faces([*frame; 2]))?
            };
            if let FeatureKind::SurfaceFillet { hold: Some(hold), .. } = kind {
                fill.extend(crate::dialogs_sweep::rail_sels(std::slice::from_ref(hold), s.active_sketch));
            }
            (Surf::simple_restore(kind)?, fill)
        }
        FeatureKind::SurfaceMorph { body, faces, base, base_face, control, control_face, projection, .. } => {
            let source = if faces.is_empty() {
                vec![Sel::Body { name: body.to_string() }]
            } else {
                faces.iter().map(|p| crate::dialogs::face_sel_on(s, Some(body.as_ref()), p.0)).collect::<Option<Vec<_>>>()?
            };
            // Each reference face as the feature finds it, by the name saved after those of `faces`
            // (#38548). One that is gone leaves its input empty, to be picked again.
            let reference = |body: &str, face: Option<&Position>, slot: usize| -> Option<Vec<Sel>> {
                let Some(p) = face else { return Some(vec![Sel::Body { name: body.to_string() }]) };
                match face_names.get(slot).filter(|name| !name.is_empty()) {
                    Some(name) => Some(crate::dialogs::tool_face_refill(s, body, name, p.0, None).into_iter().collect()),
                    None => Some(vec![crate::dialogs::face_sel_on(s, Some(body), p.0)?]),
                }
            };
            let base_sel = reference(base.as_ref(), base_face.as_ref(), faces.len())?;
            let control_sel = reference(control.as_ref(), control_face.as_ref(), faces.len() + usize::from(base_face.is_some()))?;
            let k = Surf::simple_restore(kind)?;
            let mut ins = inputs(&k);
            for (inp, items) in ins.iter_mut().zip([source, base_sel, control_sel]) {
                inp.items = items;
            }
            let mut extra = Map::new();
            if let solidcraft_engine::doc::MorphProjection::Direction { dir } = projection {
                extra.insert("projection".into(), json!("direction"));
                extra.insert("direction".into(), pt(solidcraft_engine::doc::apply_vector(frame, dir.0)));
            }
            return Some((Kind::Surface(k), ins, extra));
        }
        FeatureKind::Unstitch { body, faces, .. } | FeatureKind::ReverseNormal { body, faces } => {
            // Edges an Unstitch opens come back in the box, where they are shown on their body
            // (kept in its frame, as its faces are). When one of them is not there to pick any more,
            // the body stands in the box and they are sent back unchanged while it stays the one
            // picked and no faces are picked in their place.
            let mut opened = None;
            if let FeatureKind::Unstitch { edges, .. } = kind
                && !edges.is_empty()
            {
                let on_body = body_frame(s, body.as_ref(), frame);
                let places: Vec<Vec3> = edges.iter().map(|p| solidcraft_engine::doc::apply_point(&on_body, p.0)).collect();
                opened = places.iter().map(|p| crate::dialogs::edge_sel_shown_on(s, body.as_ref(), *p)).collect::<Option<Vec<Sel>>>();
                if opened.is_none() {
                    kept.insert("edges".into(), places.into_iter().map(pt).collect());
                    kept.insert("edges_body".into(), json!(body.to_string()));
                }
            }
            let sels: Vec<Sel> = if let Some(edges) = opened {
                edges
            } else if faces.is_empty() {
                vec![Sel::Body { name: body.to_string() }]
            } else {
                faces.iter().filter_map(|p| crate::dialogs::saved_face_sel(s, Some(body.as_ref()), p.0)).collect()
            };
            (if matches!(kind, FeatureKind::Unstitch { .. }) { Surf::Unstitch } else { Surf::ReverseNormal }, vec![sels])
        }
        FeatureKind::Stitch { bodies, body_features, form_seam: None, .. } => {
            (Surf::simple_restore(kind)?, vec![crate::dialogs::body_and_feature_sels(bodies, body_features)])
        }
        FeatureKind::Thicken { bodies, body_features, targets, target_features, .. } => {
            // An edit keeps the bodies the Thicken was told to change, as Pipe's does.
            let k = Surf::simple_restore(kind)?;
            let mut ins = inputs(&k);
            if let Some(inp) = ins.first_mut() {
                inp.items = crate::dialogs::body_and_feature_sels(bodies, body_features);
            }
            let mut extra = Map::new();
            if !targets.is_empty() {
                extra.insert("targets".into(), json!(targets));
            }
            if !target_features.is_empty() {
                extra.insert("target_features".into(), json!(target_features.iter().map(|id| id.0).collect::<Vec<_>>()));
            }
            return Some((Kind::Surface(k), ins, extra));
        }
        FeatureKind::SurfaceExtend { body, edges, angle, face, direction, up_to, neighbours, picks_on_bodies, .. } => {
            // The dialog edits the edges, the distance or the plane, face or body they go up to, the
            // continuity, and a strip at an angle or along a direction; the rest is kept as it was.
            let mut extra = Map::new();
            // Where a stored point on `name` is shown: kept in that body's frame (#32918), or in
            // the feature's component frame as designs saved before it keep them.
            let saved = |name: &str| if *picks_on_bodies { body_frame(s, name, frame) } else { *frame };
            if !*neighbours {
                extra.insert("neighbours".into(), json!(false));
            }
            // A strip's fixed direction (#34043) is a vector, not a pick: Direction shows it as saved
            // until another is picked.
            let along = direction.filter(|_| angle.is_none());
            if let Some(d) = along {
                extra.insert("direction".into(), pt(solidcraft_engine::doc::apply_vector(&saved(body.as_ref()), d.0)));
            }
            // The face its angle is measured from (#35407) shows in Measure from, by a point on it
            // where it is now, shown where the edges are. One that can't be found again is kept as
            // saved, and so is one saved with a direction, which has no use for it. It goes when a
            // chain of the edges picked has none round it (`commands`).
            let mut measured = None;
            let (mut round, mut vertices) = (Vec::new(), Vec::new());
            if let Some(p) = face {
                let now = face_names
                    .first()
                    .filter(|n| !n.is_empty())
                    .and_then(|n| solidcraft_engine::doc::naming::face_pick_on_body(&s.model.state(), body.as_ref(), n, p.0));
                if let (Some((f, _)), Some(b)) = (now, s.model.state().body(body.as_ref())) {
                    round = solidcraft_engine::kernel::face_edge_indices(&b.body, f);
                    let edges = b.body.topology();
                    vertices = (0..edges.edge_count()).flat_map(|e| edges.edge_vertices(e).unwrap_or([u32::MAX; 2])).collect();
                }
                let at = solidcraft_engine::doc::apply_point(&saved(body.as_ref()), now.map_or(p.0, |(_, on)| on));
                measured = if along.is_none() { crate::dialogs::face_sel_shown_on(s, body.as_ref(), at) } else { None };
                if measured.is_none() {
                    extra.insert("face".into(), pt(at));
                }
            }
            // The plane, face or body shows in the To Object input; one that can't be picked here is
            // kept as stored.
            // (its name comes after the reference face's)
            let to_name = kind.extend_target_slot().and_then(|slot| face_names.get(slot)).filter(|name| !name.is_empty());
            let to_pick = match (up_to, to_name) {
                (Some(ExtendTo::Face(t)), Some(name)) => {
                    let saved = (!*picks_on_bodies).then_some(frame);
                    crate::dialogs::tool_face_refill(s, t.body.as_ref(), name, t.point.0, saved)
                }
                (Some(ExtendTo::Face(t)), None) => crate::dialogs::face_sel_on(s, Some(t.body.as_ref()), t.point.0),
                // A fixed plane is kept below, not swapped for the face nearest its origin.
                (Some(ExtendTo::Plane(PlaneRef::Custom { .. })), _) => None,
                (Some(ExtendTo::Plane(plane)), _) => crate::dialogs::plane_sel(s, plane),
                (Some(ExtendTo::Body(name)), _) => Some(Sel::Body { name: name.to_string() }),
                _ => None,
            };
            match up_to {
                // Back to the bounds shows as Back to Bounds, and two faces at each other as Each
                // Other; kept here too, so that choosing Distance drops it from the feature.
                Some(ExtendTo::Bounds) => {
                    extra.insert("up_to".into(), json!("bounds"));
                }
                Some(ExtendTo::EachOther) => {
                    extra.insert("up_to".into(), json!("each_other"));
                }
                _ if to_pick.is_some() => {}
                // A named face that is gone is picked again: its old point may lie on another face.
                Some(ExtendTo::Face(_)) if to_name.is_some() => {}
                Some(ExtendTo::Face(t)) => {
                    let at = solidcraft_engine::doc::apply_point(&saved(t.body.as_ref()), t.point.0);
                    extra.insert("up_to".into(), json!({"body": t.body, "point": pt(at)}));
                }
                Some(ExtendTo::Plane(PlaneRef::Custom { plane })) => {
                    // `surface.extend` takes world coordinates as a new Extend does, and puts the
                    // kept plane back into the sheet's frame.
                    extra.insert("up_to".into(), crate::dialogs::fixed_plane_value(&saved(body.as_ref()), plane));
                }
                Some(ExtendTo::Plane(PlaneRef::Origin { name })) => {
                    extra.insert("up_to".into(), json!(name));
                }
                Some(ExtendTo::Plane(PlaneRef::Construction { feature, .. })) => {
                    let shown = s.doc.feature(feature.0).map(|f| json!(f.name)).unwrap_or_else(|| json!(feature.0));
                    extra.insert("up_to".into(), shown);
                }
                _ => {}
            }
            let mut k = Surf::simple_restore(kind)?;
            if let Surf::Extend { bounds: true, distance, .. } = &mut k {
                // A distance saved beside "bounds" has no row; Back to Bounds sends it as it was.
                extra.insert("distance".into(), json!(distance));
                // The command saves 0 mm for none given, which Distance refuses: that extent then
                // starts as in a new window.
                if *distance == "0 mm"
                    && let Some((Kind::Surface(Surf::Extend { distance: first, .. }), _)) = start(app, "surface.extend")
                {
                    *distance = first;
                }
            }
            let mut ins = inputs(&k);
            if let Some(inp) = ins.first_mut() {
                // Each edge on the sheet, in its frame: not an edge of another body that lies at
                // that point in its own.
                inp.items = if *picks_on_bodies {
                    edges.iter().filter_map(|p| crate::dialogs::edge_sel_on(s, Some(body.as_ref()), p.0)).collect()
                } else {
                    edges.iter().filter_map(edge).collect()
                };
                if let (false, Some(Sel::Edge { body: shown, .. })) = (round.is_empty(), inp.items.first()) {
                    extra.insert(KEPT_FACE_EDGES.into(), json!({"body": shown, "edges": round, "vertices": vertices, "face": measured}));
                }
            }
            if matches!(k, Surf::Extend { to_object: true, .. }) {
                let mut active = 0;
                crate::dialogs::set_object_accepting(&mut ins, &mut active, EXTEND_TO, EXTEND_TARGETS, true);
                if let Some(inp) = ins.iter_mut().find(|i| i.label == EXTEND_TO) {
                    inp.items = to_pick.into_iter().collect();
                }
            }
            if along.is_some() {
                ins.push(extend_direction_input());
            }
            if let Some(face) = measured {
                let mut input = extend_from_input();
                input.items = vec![face];
                ins.push(input);
            }
            return Some((Kind::Surface(k), ins, extra));
        }
        FeatureKind::SurfaceTrim {
            body,
            plane,
            tool,
            tool_body,
            keep,
            keep_more,
            curves,
            with,
            keep_with,
            with_more,
            keep_with_more,
            stitch,
            extend,
        } => {
            // The frame the trimmed sheet is shown in, with the moves not captured yet: Surface
            // Trim saves its fixed plane and its points to keep in the sheet's own frame (#32940),
            // and `surface.trim` takes what the dialog sends back out of this frame again.
            let sheet_frame = || shown_frame(s, body.as_ref(), frame);
            // The points to keep, of the trimmed sheet and of a mutual trim's other sheets, are
            // saved in the trimmed sheet's frame: they are looked up where that frame shows them,
            // a move not captured yet included. Placed by each body's saved frame instead, a point
            // on a sheet a pending move took off its own plane would miss it.
            // A point on no face (one a script gave off the sheet) can't be shown: the points are
            // then kept whole, and sent back while the box is left as it is.
            let mut shown_faces = |key: &str, pts: &mut dyn Iterator<Item = &Position>| -> Vec<Sel> {
                let placed = sheet_frame();
                let at: Vec<Vec3> = pts.map(|p| solidcraft_engine::doc::apply_point(&placed, p.0)).collect();
                let found: Vec<Sel> = at.iter().filter_map(|p| crate::dialogs::face_sel_shown(s, *p)).collect();
                if found.len() < at.len() {
                    let points = one_or_list(at.into_iter().map(pt).collect());
                    kept.insert(key.into(), json!({"picks": trim_keep_picks(&found), "points": points}));
                }
                found
            };
            let [saved_keep, saved_keep_with] = TRIM_SAVED_KEEPS;
            let keep_picks = shown_faces(saved_keep, &mut std::iter::once(keep).chain(keep_more));
            let keep_with_picks = shown_faces(saved_keep_with, &mut keep_with.iter());
            // A trim of three or more surfaces (#34049): the dialog shows the first other surface;
            // the rest, with what to keep of each, are kept and sent back with it, where they are
            // shown, as the first other surface's points are.
            if with.is_some() && !with_more.is_empty() {
                kept.insert("with_more".into(), json!(with_more.iter().map(ToString::to_string).collect::<Vec<_>>()));
                let placed = sheet_frame();
                let shown = |p: &Position| {
                    let q = solidcraft_engine::doc::apply_point(&placed, p.0);
                    json!([q.x, q.y, q.z])
                };
                let keeps: Vec<Value> = keep_with_more
                    .iter()
                    .map(|k| match k.as_slice() {
                        [one] => shown(one),
                        many => json!(many.iter().map(shown).collect::<Vec<_>>()),
                    })
                    .collect();
                kept.insert("keep_with_more".into(), json!(keeps));
            }
            let tools: Vec<Sel> = match (with, curves) {
                (Some(_), _) => Vec::new(),
                (None, Some(c)) if c.curves.is_empty() => {
                    let st = crate::open_meshing::session_world(s);
                    st.sketch(c.sketch.0)
                        .map(|ss| {
                            ss.sketch
                                .curves
                                .iter()
                                .filter(|k| !k.construction)
                                .map(|k| crate::selection::curve_pick(&k.id, c.sketch.0, s.active_sketch))
                                .collect()
                        })
                        .unwrap_or_default()
                }
                (None, Some(c)) => c.curves.iter().map(|id| crate::selection::curve_pick(id, c.sketch.0, s.active_sketch)).collect(),
                (None, None) => match tool_body {
                    Some(body) => vec![Sel::Body { name: body.to_string() }],
                    None => match plane {
                        PlaneRef::Custom { plane } if tool.is_none() => {
                            // Surface Trim evaluates a fixed plane in the sheet's own frame,
                            // even when a different component owns the trim (#32940). The frame
                            // is the one the sheet is shown in, with the moves not captured yet,
                            // as `surface.trim` takes the plane back out of it.
                            kept.insert("plane".into(), crate::dialogs::fixed_plane_value(&sheet_frame(), plane));
                            Vec::new()
                        }
                        _ => tool_sel(app, plane, tool.as_ref(), face_names.first(), frame).into_iter().collect(),
                    },
                },
            };
            keep_tool_face(&mut kept, tool.as_ref(), &tools);
            (
                Surf::Trim {
                    extend: *extend,
                    stitch: *stitch,
                    direction: curves.as_ref().and_then(|c| c.direction.map(|d| d.0)),
                    face_normal: curves.as_ref().is_some_and(|c| c.face_normal),
                },
                vec![
                    vec![Sel::Body { name: body.to_string() }],
                    tools,
                    keep_picks,
                    with.iter().map(|n| Sel::Body { name: n.to_string() }).collect(),
                    keep_with_picks,
                ],
            )
        }
        FeatureKind::SplitFace { faces, body, face_bodies, plane, tool, sketch, loops, wires, direction, .. } => {
            // The splitting tool: a plane, a face, the sketch whose curves divide the face
            // (#17555), or the sketch's 3D curves that do, each picked (#22414). A sketch that is
            // gone keeps its place in the kept values, as before.
            let tool_picks: Vec<Sel> = match sketch {
                Some(sk) => {
                    let named = if wires.is_empty() {
                        let every = every_split_wire(app, sk.0);
                        if !every.is_empty() {
                            // Saved with every 3D curve (none named): kept so while they stay picked.
                            kept.insert("wires".into(), json!([]));
                        }
                        every
                    } else {
                        wires.clone()
                    };
                    if named.is_empty() {
                        sketch_tool(app, sk.0).into_iter().collect()
                    } else {
                        named.into_iter().map(|id| Sel::ExternalSketchCurve { sketch: sk.0, id }).collect()
                    }
                }
                None => Vec::new(),
            };
            if let Some(sketch) = sketch {
                // A split that is edited keeps the `loops` it was made with.
                kept.insert("loops".into(), json!(*loops));
                if tool_picks.is_empty() {
                    kept.insert("sketch".into(), json!(sketch.0));
                }
            }
            // A fixed plane and the tool's point are kept in the frame of the body that is split, and
            // in the feature's component where there are several.
            let saved = body.as_ref().map_or(*frame, |body| shown_frame(s, body.as_ref(), frame));
            // A fixed plane is kept as given (origin and normal), not swapped for a pick. A face
            // tool of a split across bodies reopens on its own body, by its saved name if it has one.
            let tool_items: Vec<Sel> = match (tool, plane) {
                _ if !tool_picks.is_empty() => tool_picks,
                (Some(tool), _) if !face_bodies.is_empty() => {
                    let body = tool.body.as_ref();
                    match face_names.get(faces.len()).filter(|name| !name.is_empty()) {
                        Some(name) => crate::dialogs::tool_face_refill(s, body, name, tool.point.0, None),
                        None => crate::dialogs::saved_face_sel(s, Some(body), tool.point.0),
                    }
                    .into_iter()
                    .collect()
                }
                (None, PlaneRef::Custom { plane }) if sketch.is_none() => {
                    kept.insert("plane".into(), crate::dialogs::fixed_plane_value(&saved, plane));
                    Vec::new()
                }
                _ => tool_sel(app, plane, tool.as_ref(), face_names.get(faces.len()), &saved).into_iter().collect(),
            };
            keep_tool_face(&mut kept, tool.as_ref(), &tool_items);
            // The saved direction in world axes, as a picked direction is: Edit Feature maps both
            // back into the split's component frame, so a component turned since keeps its saved
            // direction on OK. One that points along a world origin axis is that axis picked; any
            // other stays as saved.
            let world = direction.map(|d| solidcraft_engine::doc::apply_vector(frame, d.0));
            let axis = world.and_then(|d| [("X", Vec3::X), ("Y", Vec3::Y), ("Z", Vec3::Z)].into_iter().find(|(_, a)| *a == d));
            let saved = world.filter(|_| axis.is_none());
            let k = Surf::SplitFace { direction: saved, keep_direction: saved.is_some() };
            let along: Vec<Sel> = axis.map(|(name, _)| Sel::Axis { name: name.into(), feature: None }).into_iter().collect();
            let face_items = if face_bodies.is_empty() {
                let on = body.as_ref().map(|b| b.as_ref());
                faces.iter().filter_map(|p| crate::dialogs::saved_face_sel(s, on, p.0)).collect()
            } else {
                faces
                    .iter()
                    .zip(face_bodies)
                    .enumerate()
                    .filter_map(|(i, (face, body))| {
                        let body = body.as_ref();
                        match face_names.get(i).filter(|name| !name.is_empty()) {
                            Some(name) => crate::dialogs::named_refill_on_body(s, body, name, face.0),
                            None => crate::dialogs::face_sel_on(s, Some(body), face.0),
                        }
                    })
                    .collect::<Vec<_>>()
            };
            if !face_bodies.is_empty() && face_items.len() != faces.len() {
                kept.insert(SPLIT_MISSING_TARGET.into(), json!(true));
            }
            (k, vec![face_items, tool_items, along])
        }
        _ => return None,
    };
    let mut ins = inputs(&k);
    if matches!(k, Surf::Loft { .. }) {
        // The rail rows grow to one per stored rail (#12185).
        let mut fill = fill.into_iter();
        if let Some(inp) = ins.first_mut() {
            inp.items = fill.next().unwrap_or_default();
        }
        crate::dialogs_sweep::fill_rails(&mut ins, 1, fill);
        crate::dialogs_sweep::grow_rails(&mut ins, 1);
    } else {
        for (inp, items) in ins.iter_mut().zip(fill) {
            inp.items = items;
        }
        open_mirrors(&mut k, &mut ins, mirror_planes);
    }
    if matches!(k, Surf::SplitFace { .. }) {
        // A plane, face or planar sketch tool reopens as the one pick it was; 3D curves as several.
        sync_split_tool(s, &mut ins);
    }
    Some((Kind::Surface(k), ins, kept))
}

/// The guide actually used by the current loft preview, in the same coordinates as the preview body.
pub(crate) fn loft_guides(app: &crate::SolveApp) -> &[Vec<Vec3>] {
    if matches!(app.dialog.as_ref().map(|d| &d.kind),
        Some(Kind::Surface(Surf::Loft { adapt_guide, guide_alignment, .. }))
            if guide_alignment.map_or(*adapt_guide, |ends| ends.contains(&true)))
        && app.preview.active
        && !app.preview.busy
        && !app.preview.rolled_back
    {
        &app.preview.loft_guides
    } else {
        &[]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A kept reference face with the edges 0 and 1 round it, of a body whose edges 0 to 3 follow
    /// each other from vertex 0 to 4, with 4 apart from them: it goes with a chain of picks while one
    /// of them is round it, in any order, and with several only while each has one.
    #[test]
    fn a_kept_reference_face_needs_an_edge_of_every_chain() {
        let extra = json!({KEPT_FACE_EDGES: {"body": "Box", "edges": [0, 1], "vertices": [0, 1, 1, 2, 2, 3, 3, 4, 5, 6]}});
        let keeps = |body: &str, edges: &[usize]| {
            let picks: Vec<Sel> = edges.iter().map(|i| Sel::Edge { body: body.into(), index: *i, point: Vec3::ZERO }).collect();
            keeps_reference_face(extra.as_object().unwrap(), &picks)
        };
        for edges in [&[0][..], &[0, 1], &[1, 2, 3], &[3, 1, 2], &[3, 2, 1]] {
            assert!(keeps("Box", edges), "{edges:?}");
        }
        for edges in [&[][..], &[2], &[0, 4], &[4, 0], &[0, 2], &[0, 3], &[1, 3]] {
            assert!(!keeps("Box", edges), "{edges:?}");
        }
        assert!(!keeps("Other", &[0]));
        assert!(keeps_reference_face(&Map::new(), &[]));
    }

    #[test]
    fn refined_weld_dialog_uses_two_saved_refined_forms_in_pick_order() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        let created = app.session.execute("component.create", &json!({"name":"Form skins"})).unwrap();
        let component = created["component"].as_u64().unwrap();
        let first = created["occurrence"].as_u64().unwrap();
        let mut sources = Vec::new();
        for name in ["First skin", "Second skin"] {
            app.session.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[12,12,1],"segments":[2,2,1],"levels":0})).unwrap();
            app.session.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
            let committed = app.session.execute("form.prototype.commit", &json!({"name":name,"tolerance":0.05})).unwrap();
            let feature = committed["feature"].as_u64().unwrap();
            let body = committed["created_bodies"][0].as_str().unwrap().to_owned();
            sources.push((feature, Sel::Body { name: body }));
        }
        app.session.execute("component.activate", &json!({"component":0})).unwrap();
        app.session.execute("occurrence.copy", &json!({"occurrence":first,"translate":[0,0,30]})).unwrap();
        app.session.execute("component.activate", &json!({"component":component})).unwrap();
        assert!(app.session.active_occurrence_path.is_none());
        let dialog = crate::dialogs::Dialog::for_command(&app, "form.refined_weld").unwrap();
        assert_eq!(dialog.command(), Some("form.refined_weld"));
        let (kind, mut picks) = start(&app, "form.refined_weld").unwrap();
        let Kind::Surface(k) = kind else { panic!("expected a Surface dialog") };
        assert_eq!(k, Surf::RefinedWeld);
        picks[0].items.push(sources[1].1.clone());
        assert!(commands(&app, &k, &picks, &Map::new()).is_err());
        let world = app.session.world_state().unwrap();
        let placed = |feature| {
            let name = world.bodies.iter().find(|body| body.feature == feature && body.definition_name() != body.name).unwrap().name.clone();
            Sel::Body { name }
        };
        picks[0].items.push(placed(sources[1].0));
        assert!(commands(&app, &k, &picks, &Map::new()).is_err(), "two instances of the same feature do not create two sources");
        picks[0].items[1] = placed(sources[0].0);
        let before = app.session.doc.to_json();
        assert_eq!(
            commands(&app, &k, &picks, &Map::new()).unwrap(),
            vec![("form.refined_weld".to_owned(), json!({"features":[sources[1].0,sources[0].0]}))]
        );
        assert_eq!(app.session.doc.to_json(), before);
    }

    /// The Patch, Blend, Boundary and Match rows are the kit's one continuity picker over what
    /// their construction builds. Every level reads as its friendly name with its code after it
    /// ("Curvature (G2)", owner's decision of 2026-12-06) in each complete catalogue and the RTL
    /// ones, its hover line names the code, and the kit's word for it is the kernel's.
    /// A saved level the construction does not offer (one another kernel left out, or that a
    /// design kept) stays shown in the row and kept, never lowered to the lowest offered: Match
    /// offers G1 to G3, and a G4 stays G4 until another level is chosen.
    #[test]
    fn a_saved_level_that_is_not_offered_stays_shown_and_kept() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.start", json!({"command": "surface.match"}));
        h.frames(3);
        if let Some(crate::dialogs::Dialog { kind: Kind::Surface(Surf::Match { order, .. }), .. }) = h.app.dialog.as_mut() {
            *order = Continuity::G4;
        }
        h.frames(3);
        assert!(h.widget("Smooth curvature change (G4)").is_some(), "the saved level shows");
        assert!(matches!(h.app.dialog.as_ref().unwrap().kind, Kind::Surface(Surf::Match { order: Continuity::G4, .. })), "and is kept");
        h.step(&json!({"click": {"handle": "dialog:Continuity"}})).unwrap();
        h.frames(2);
        h.step(&json!({"click": {"handle": "dialog:Continuity:Curvature (G2)"}})).unwrap();
        h.frames(2);
        assert!(
            matches!(h.app.dialog.as_ref().unwrap().kind, Kind::Surface(Surf::Match { order: Continuity::G2, .. })),
            "an offered level is chosen"
        );
    }

    /// A row that asks the kernel for its levels keeps a saved level outside them shown: Match
    /// builds G1 to G3, and a saved G4 widens the run to it; nothing saved, or a level inside,
    /// leaves the kernel's run.
    #[test]
    fn offered_levels_keep_a_saved_level_shown() {
        assert_eq!(offered_keeping(Construction::Match, None), Levels::new(1, 3));
        assert_eq!(offered_keeping(Construction::Match, Some(2)), Levels::new(1, 3));
        assert_eq!(offered_keeping(Construction::Match, Some(4)), Levels::new(1, 4));
        assert_eq!(offered_keeping(Construction::Extend, None), Levels::new(1, 2), "Tangent and Curvature beside Natural");
        assert_eq!(offered_keeping(Construction::LoftEnds, None), Levels::new(0, 3), "a loft's ends, Position to Curvature change");
        assert_eq!(offered_keeping(Construction::LoftEnds, Some(4)), Levels::new(0, 4));
    }

    /// A saved law extension at the right angle the window writes reopens as Perpendicular, either
    /// side; any other angle (or a parameter) reopens as Angle.
    #[test]
    fn a_law_extension_at_a_right_angle_reopens_as_perpendicular() {
        use solidcraft_engine::doc::ExtendMode;
        for a in ["90 deg", " -90 deg "] {
            assert_eq!(extend_mode_index(ExtendMode::Law, Some(a)), EXTEND_PERPENDICULAR, "{a}");
        }
        for a in [None, Some("30 deg"), Some("A"), Some("89 deg")] {
            assert_eq!(extend_mode_index(ExtendMode::Law, a), EXTEND_LAW, "{a:?}");
        }
        assert_eq!(extend_mode_index(ExtendMode::Tangent, Some("90 deg")), 1);
    }

    #[test]
    fn continuity_rows_name_the_level_then_its_code() {
        crate::i18n::install();
        for orders in [patch_orders(), blend_orders(), boundary_orders()] {
            assert_eq!(orders.first(), Some(&Continuity::G0), "{orders:?}");
        }
        assert_eq!(blend_orders().last(), Some(&Continuity::G3), "a blend builds up to G3 today");
        assert_eq!(levels(&Construction::Match.offered()).labels(), &["Tangent (G1)", "Curvature (G2)", "Curvature change (G3)"]);
        for g in Continuity::ALL {
            assert_eq!(continuity::word(g.order()), g.as_str());
        }
        for lang in ["en", "ar", "he", "ja", "zh", "de", "ko"] {
            let locale = solidcraft_ui_text::Locale::for_language(lang);
            for g in Continuity::ALL {
                let key = continuity::label(g.order());
                let (label, tip) = (locale.label(key), locale.text(continuity::tip_id(g.order())));
                if ["ar", "he", "ja", "zh"].contains(&lang) {
                    assert_ne!(label, key, "{lang}: {g:?} has no label");
                }
                assert!(label.contains(g.code()), "{lang}: the {g:?} label names its code: {label}");
                assert!(tip.contains(g.code()), "{lang}: the {g:?} hover text names its code: {tip}");
            }
        }
        assert_eq!(continuity_help(levels(&blend_orders()), None).lines().count(), 4);
        // The patch's own line says what it does at a corner whose faces' curvatures differ.
        let note = patch_corner_note();
        assert!(note.contains("corner") && note.contains("G1"), "{note}");
    }
}
