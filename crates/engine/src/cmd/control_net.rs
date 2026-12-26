//! Control nets: the control points of the B-spline surface a face lies on, read as data
//! (`model.control_net`) and drawn over the model (`inspect.control_net`). Both read; neither
//! changes the design or takes an undo step.

use serde_json::Value;
use solidcraft_kernel::api::record::Vec3;

use super::CommandSpec;
use crate::kernel::nets::{FaceNet, GapTrend, KnotCheck, MAX_NET_POINTS, NetCheck, NetDirection, NetRefused, RemovedKnot};
use crate::params::{bad, vec3};
use crate::schema::control_net::{
    BODY, BOTH, CHECK_VERSION, CheckThresholds, CheckTolerance, CheckedNet, ControlNet, ControlNetParams, CreaseFinding, CreaseGap, CreaseKnot,
    CreaseLaw, CreaseOutlier, DistinctKnot, FACE, FRAME, InspectNetParams, InspectNetReply, KnotRemoved, KnotsFinding, LawTrend, LineDirection,
    NET_VERSION, NearFinding, NetCheckParams, NetCheckReply, NetEditable, NetFace, NetFinding, NetFrame, NetShow, NetSurface, PRESET, SHOW, ShownNet,
    ShownNets, SkippedCheck, TOLERANCE, TolerancePreset, Uv, body_name, net_face, net_frame, net_preset, net_show, net_tolerance,
};
use crate::schema::sketch_inspect::{AnalysisCleared, MAX_ISO_FACES};
use crate::schema::{TypedContract, output_schema_for};
use crate::status_items::StatusId;
use crate::{EngineError, NetPick, Result, Session};

const READ_CONTRACT: TypedContract<ControlNetParams> = TypedContract::new();
const SHOW_CONTRACT: TypedContract<InspectNetParams> = TypedContract::new();
const CHECK_CONTRACT: TypedContract<NetCheckParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("model.control_net", "Read Control Net", crate::checked!("model.control_net", read_net))
        .icon("spline_cv")
        .noundo()
        .read_only()
        .contract(&READ_CONTRACT)
        .output(output_schema_for::<ControlNet>)
        .params(
            "face: [x,y,z] a point on the face | {\"name\": face name from model.faces} | {\"index\": k} (needs `body`); \
             body?: name (narrows a point or a name to its faces); frame?: world (default: where the body is placed) | \
             component (the body's own component's frame). → the control net of the B-spline surface the face lies on: \
             version, body, face, face_name, frame, surface (spline|rational_spline|offset: the face keeps its offset as its \
             definition, and this is the net stored beside it, its bound certified only where inspect.face_kernel_info says proved), trimmed (the face is less than its \
             whole surface; the net is the whole surface's), same_sense (the face's outward normal is ∂S/∂u × ∂S/∂v), \
             degree {u,v}, count {u,v}, knots {u,v}, distinct_knots {u,v: [{value, multiplicity}]}, clamped {u,v}, \
             periodic {u,v}, domain {u,v: [start, end]}, control_points[i][j] (i the u index, j the v index; mm), \
             weights (laid out as control_points; null unless the net is rational), ties ([[i,j]…] groups of points that are one \
             point) and editable {ok, reason?: trimmed|periodic|unclamped}. A face on a plane, an analytic surface, a \
             round or a sweep has no control net and is refused, naming its surface; edit?: true reads the net \
             surface.edit_face moves instead, an analytic face's exact NURBS form (same_sense null)",
        ),
    CommandSpec::new("inspect.control_net_check", "Check Control Net", crate::checked!("inspect.control_net_check", check_net))
        .icon("spline_cv")
        .noundo()
        .read_only()
        .contract(&CHECK_CONTRACT)
        .output(output_schema_for::<NetCheckReply>)
        .params(
            "face: [x,y,z] a point on the face | {\"name\": face name} | {\"index\": k} (needs `body`); body?: name; \
             preset?: print (0.2 mm, the default) | machine (0.05 mm); tolerance_mm?: a typed tolerance instead (0 < t <= 100). \
             -> findings on the control net of the B-spline surface the face lies on, each with a stable id and kind: \
             near_coincident (two points much closer than the net's typical spacing: points, distance_mm, at, \
             join_moves_at_most_mm, within_tolerance), uneven_crease (two neighbouring rows or columns that nearly meet along \
             a run but unevenly: direction, lines, run, gaps, law {trend: steady|rising|falling|turning, start_mm, end_mm, hard: [first, last] | null}, outliers \
             [{index, point, gap_mm, law_gap_mm, off_mm, along_mm, across_mm, along_run}], turns, knot {value, multiplicity}, \
             at) and removable_knots (knots the kernel removes within the tolerance: removed {u,v}, points_before, \
             points_after, count_after, bound_mm, the kernel's certified bound). Also tolerance, net, thresholds \
             {typical_spacing_mm, near_mm, crease_gap_mm}, near_truncated and skipped checks with their reasons. Read-only; \
             points in the world frame",
        ),
    CommandSpec::new("inspect.control_net", "Control Net Analysis", crate::checked!("inspect.control_net", show_nets))
        .at("SKETCH", "INSPECT")
        .icon("spline_cv")
        .noundo()
        .contract(&SHOW_CONTRACT)
        .output(output_schema_for::<InspectNetReply>)
        .params(
            "faces: [[x,y,z]…] points on faces of visible bodies (1…100); show?: {points?: true (a marker at each control \
             point), polygon?: true (the lines joining neighbouring control points along u and v)}; add?: true keeps the \
             nets already shown; clear?: true turns the analysis off. → nets: [{body, face, face_name, count {u,v}, \
             degree {u,v}, drawn_points, drawn_segments}] every net shown; the viewport draws them over the model. Each \
             face must lie on a B-spline surface of its own (a trimmed face shows its whole surface's net)",
        ),
];

/// `inspect.control_net_check`'s reply from the kernel's findings, each with its stable id.
fn check_reply(body: String, face: usize, face_name: Option<String>, tolerance: CheckTolerance, check: NetCheck) -> NetCheckReply {
    let tol = tolerance.mm;
    let mut findings: Vec<NetFinding> = Vec::new();
    for p in &check.near {
        let [[ai, aj], [bi, bj]] = [p.a, p.b];
        findings.push(NetFinding::NearCoincident(NearFinding {
            id: format!("near_coincident:{ai}.{aj}-{bi}.{bj}"),
            points: [p.a, p.b],
            distance_mm: p.distance,
            at: p.midpoint,
            join_moves_at_most_mm: p.join_bound,
            within_tolerance: p.join_bound.map(|j| j <= tol),
        }));
    }
    for c in &check.creases {
        let (direction, letter) = match c.direction {
            NetDirection::U => (LineDirection::U, 'u'),
            NetDirection::V => (LineDirection::V, 'v'),
        };
        let ([l0, l1], [r0, r1]) = (c.lines, c.run);
        findings.push(NetFinding::UnevenCrease(CreaseFinding {
            id: format!("uneven_crease:{letter}{l0}-{l1}:{r0}-{r1}"),
            direction,
            lines: c.lines,
            run: c.run,
            gaps: c.gaps.iter().map(|g| CreaseGap { index: g.index, position_mm: g.position, gap_mm: g.gap }).collect(),
            law: CreaseLaw {
                trend: match c.law.trend {
                    GapTrend::Steady => LawTrend::Steady,
                    GapTrend::Rising => LawTrend::Rising,
                    GapTrend::Falling => LawTrend::Falling,
                    GapTrend::Turning => LawTrend::Turning,
                },
                start_mm: c.law.start,
                end_mm: c.law.end,
                hard: c.law.hard,
            },
            outliers: c
                .outliers
                .iter()
                .map(|o| CreaseOutlier {
                    index: o.index,
                    point: o.point,
                    gap_mm: o.gap,
                    law_gap_mm: o.law_gap,
                    off_mm: o.off,
                    along_mm: o.along,
                    across_mm: o.across,
                    along_run: o.along_run,
                })
                .collect(),
            turns: c.turns,
            knot: CreaseKnot { value: c.parameter, multiplicity: c.multiplicity },
            at: c.midpoint,
        }));
    }
    let [cu, cv] = check.net.count;
    let mut skipped = Vec::new();
    match &check.knots {
        KnotCheck::Removable { removed: [u, v], count, bound } => {
            let list = |k: &[RemovedKnot]| -> Vec<KnotRemoved> { k.iter().map(|r| KnotRemoved { value: r.value, times: r.times }).collect() };
            findings.push(NetFinding::RemovableKnots(KnotsFinding {
                id: "removable_knots".into(),
                removed: Uv { u: list(u), v: list(v) },
                points_before: cu.saturating_mul(cv),
                points_after: count[0].saturating_mul(count[1]),
                count_after: (*count).into(),
                bound_mm: *bound,
                tolerance_mm: tol,
            }));
        }
        KnotCheck::NoneRemovable => {}
        KnotCheck::Skipped(why) => skipped.push(SkippedCheck { check: "removable_knots".into(), reason: why.code().into() }),
    }
    NetCheckReply {
        version: CHECK_VERSION,
        body,
        face,
        face_name,
        tolerance,
        net: CheckedNet {
            surface: net_surface(&check.net),
            count: check.net.count.into(),
            degree: check.net.degree.into(),
            trimmed: check.net.trimmed,
        },
        thresholds: CheckThresholds { typical_spacing_mm: check.spacing, near_mm: check.near_limit, crease_gap_mm: check.crease_limit },
        findings,
        near_truncated: check.near_truncated,
        skipped,
        param_warnings: Vec::new(),
    }
}

/// `inspect.control_net_check`: the findings on a face's control net, as data for hints.
fn check_net(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "inspect.control_net_check";
    let body = body_name(p.get("body")).ok_or_else(|| bad(cmd, BODY))?;
    let face = p.get("face").ok_or_else(|| bad(cmd, "`face` is required")).and_then(|v| net_face(v).ok_or_else(|| bad(cmd, FACE)))?;
    let preset = net_preset(p.get("preset")).ok_or_else(|| bad(cmd, PRESET))?;
    let typed = net_tolerance(p.get("tolerance_mm")).ok_or_else(|| bad(cmd, TOLERANCE))?;
    let tolerance = match (preset, typed) {
        (Some(_), Some(_)) => return Err(bad(cmd, BOTH)),
        (None, Some(mm)) => CheckTolerance { mm, preset: None },
        (preset, None) => {
            let preset = preset.unwrap_or(TolerancePreset::Print);
            CheckTolerance { mm: preset.mm(), preset: Some(preset) }
        }
    };
    let st = s.world_state()?;
    let (b, index) = locate(cmd, &st, body, &face)?;
    let check = crate::kernel::nets::check_net(&b.body, index, MAX_NET_POINTS, tolerance.mm).map_err(|r| refused(cmd, &r))?;
    let reply = check_reply(b.name.clone(), index, face_name(b, index), tolerance, check);
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

/// A refusal of the kernel's, as the command's error.
fn refused(cmd: &str, r: &NetRefused) -> EngineError {
    bad(cmd, r.to_string())
}

/// The nearest face to `at` of the bodies `bodies` yields, within each body's pick tolerance.
fn face_near<'a>(bodies: impl Iterator<Item = &'a solidcraft_doc::ModelBody>, at: Vec3) -> Option<(&'a solidcraft_doc::ModelBody, usize)> {
    bodies
        .filter_map(|b| {
            // A B-rep body's face is found by exact distance: a curved face's display mesh lies
            // inside its surface, so another body's mesh can lie nearer a point on the face.
            let (d, f) = if b.body.is_mesh() { solidcraft_doc::appearance::nearest_face(b, at)? } else { b.body.nearest_face(at)? };
            (d <= solidcraft_doc::appearance::pick_tolerance(b)).then_some((d, b, f))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, b, f)| (b, f))
}

/// Face `face`'s name in `b`, when it has one.
fn face_name(b: &solidcraft_doc::ModelBody, face: usize) -> Option<String> {
    solidcraft_doc::naming::face_names(b).get(face).cloned()
}

/// `knots`' values, each once, with how many times each is repeated (exactly equal knots).
fn distinct(knots: &[f64]) -> Vec<DistinctKnot> {
    let mut out: Vec<DistinctKnot> = Vec::new();
    for &k in knots {
        match out.last_mut() {
            Some(last) if last.value.to_bits() == k.to_bits() => last.multiplicity += 1,
            _ => out.push(DistinctKnot { value: k, multiplicity: 1 }),
        }
    }
    out
}

/// `flat`, row by row of `cols` each.
fn rows<T: Copy>(flat: &[T], cols: usize) -> Vec<Vec<T>> {
    flat.chunks(cols.max(1)).map(<[T]>::to_vec).collect()
}

/// The body and face `face` names in `st` (narrowed to `body` when given).
fn locate<'a>(cmd: &str, st: &'a solidcraft_doc::ModelState, body: Option<&str>, face: &NetFace) -> Result<(&'a solidcraft_doc::ModelBody, usize)> {
    if let Some(name) = body
        && st.body(name).is_none()
    {
        return Err(bad(cmd, super::no_body(name, st.bodies.iter().map(|b| b.name.as_str()))));
    }
    Ok(match face {
        NetFace::Point(at) => {
            let bodies = st.bodies.iter().filter(|b| body.is_none_or(|n| b.name == n));
            face_near(bodies, *at).ok_or_else(|| bad(cmd, "no face there"))?
        }
        NetFace::Name(name) => {
            let hit = solidcraft_doc::naming::locate_one(st, body, name).map_err(|why| bad(cmd, why))?;
            (st.bodies.get(hit.body).ok_or_else(|| bad(cmd, format!("no face is named `{name}`")))?, hit.face)
        }
        NetFace::Index(k) => {
            let name = body.ok_or_else(|| bad(cmd, "`face: {\"index\": k}` needs `body`"))?;
            (st.body(name).ok_or_else(|| bad(cmd, format!("no body `{name}`")))?, *k)
        }
    })
}

/// `model.control_net`: the control net of the B-spline surface a face lies on, as data.
fn read_net(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "model.control_net";
    let body = body_name(p.get("body")).ok_or_else(|| bad(cmd, BODY))?;
    let face = p.get("face").ok_or_else(|| bad(cmd, "`face` is required")).and_then(|v| net_face(v).ok_or_else(|| bad(cmd, FACE)))?;
    let frame = net_frame(p.get("frame")).ok_or_else(|| bad(cmd, FRAME))?;
    let st = s.world_state()?;
    let (b, index) = locate(cmd, &st, body, &face)?;
    // The component frame: the body as its component models it, whose faces are the placed
    // body's, in the same order.
    let model;
    let read_from = match frame {
        NetFrame::World => b,
        NetFrame::Component => {
            model = s.model.state();
            model
                .body(b.definition_name())
                .ok_or_else(|| bad(cmd, format!("`{}` has no body of its own to read in its component's frame", b.name)))?
        }
    };
    let read = if p.get("edit").and_then(Value::as_bool) == Some(true) { crate::kernel::nets::edit_net } else { crate::kernel::nets::face_net };
    let net = read(&read_from.body, index, MAX_NET_POINTS).map_err(|r| refused(cmd, &r))?;
    let reply = net_reply(b.name.clone(), index, face_name(b, index), frame, net);
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

/// The kind of surface `net`'s face is kept as.
fn net_surface(net: &FaceNet) -> NetSurface {
    if net.offset {
        NetSurface::Offset
    } else if net.rational {
        NetSurface::RationalSpline
    } else {
        NetSurface::Spline
    }
}

/// The kernel's net as `model.control_net`'s reply.
fn net_reply(body: String, face: usize, face_name: Option<String>, frame: NetFrame, net: FaceNet) -> ControlNet {
    let [_, cols] = net.count;
    let surface = net_surface(&net);
    let [u, v] = net.knots;
    ControlNet {
        version: NET_VERSION,
        body,
        face,
        face_name,
        frame,
        surface,
        trimmed: net.trimmed,
        same_sense: net.same_sense,
        degree: net.degree.into(),
        count: net.count.into(),
        distinct_knots: Uv { u: distinct(&u), v: distinct(&v) },
        knots: Uv { u, v },
        clamped: net.clamped.into(),
        periodic: net.periodic.into(),
        domain: net.domain.into(),
        control_points: rows(&net.points, cols),
        weights: net.weights.as_deref().map(|w| rows(w, cols)),
        ties: net.ties,
        editable: match net.editable {
            Ok(()) => NetEditable { ok: true, reason: None },
            Err(r) => NetEditable { ok: false, reason: Some(r.code().to_owned()) },
        },
        param_warnings: Vec::new(),
    }
}

/// What is drawn of one face's net: the polygon's lines and the point markers, in the world.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NetOverlay {
    /// The lines joining neighbouring control points along u and along v.
    pub segments: Vec<[Vec3; 2]>,
    /// A marker per control point, points that are one point ([`FaceNet::ties`]) once.
    pub points: Vec<Vec3>,
}

/// What `show` draws of `net`.
fn overlay(net: &FaceNet, show: NetShow) -> NetOverlay {
    let [rows, cols] = net.count;
    let at = |i: usize, j: usize| net.point(i, j).map(|[x, y, z]| Vec3::new(x, y, z));
    let mut out = NetOverlay::default();
    if show.polygon {
        for i in 0..rows {
            for j in 0..cols {
                let here = at(i, j);
                for next in [at(i, j + 1), at(i + 1, j)] {
                    if let (Some(a), Some(b)) = (here, next) {
                        out.segments.push([a, b]);
                    }
                }
            }
        }
    }
    if show.points {
        // Every point but the second and later of each group of points that are one point.
        let repeated: std::collections::HashSet<[usize; 2]> = net.ties.iter().flat_map(|g| g.iter().skip(1).copied()).collect();
        for i in 0..rows {
            for j in 0..cols {
                if !repeated.contains(&[i, j])
                    && let Some(p) = at(i, j)
                {
                    out.points.push(p);
                }
            }
        }
    }
    out
}

/// `inspect.control_net`: the picked faces' control nets, kept so the viewport draws them. View
/// state only, like the other analyses: the design and its undo history are untouched.
fn show_nets(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "inspect.control_net";
    let flag = |key: &str| match p.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(v) => v.as_bool().ok_or_else(|| bad(cmd, format!("`{key}` must be true or false"))),
    };
    let (clear, add) = (flag("clear")?, flag("add")?);
    if clear {
        s.control_nets.clear();
        s.status_slot(StatusId::ControlNet, false);
        s.refresh_display();
        let cleared = AnalysisCleared { analysis: "control_net".into(), cleared: true, param_warnings: Vec::new() };
        return serde_json::to_value(InspectNetReply::Cleared(cleared)).map_err(|e| bad(cmd, e.to_string()));
    }
    let show = net_show(p.get("show")).ok_or_else(|| bad(cmd, SHOW))?;
    let faces = p.get("faces").and_then(Value::as_array).ok_or_else(|| bad(cmd, "`faces` must list points [x,y,z] on faces"))?;
    if faces.is_empty() || faces.len() > MAX_ISO_FACES {
        return Err(bad(cmd, format!("`faces` must list 1…{MAX_ISO_FACES} points [x,y,z] on faces")));
    }
    let st = s.world_state()?;
    let mut picks: Vec<(usize, NetPick)> = Vec::new();
    for v in faces {
        let at = vec3(v).ok_or_else(|| bad(cmd, "`faces` must list points [x,y,z] on faces"))?;
        let (b, face) = face_near(st.bodies.iter().filter(|b| s.body_visible(&b.name)), at).ok_or_else(|| bad(cmd, "no face there"))?;
        // Each face is read now, so a face with no net is refused rather than drawn as nothing.
        crate::kernel::nets::face_net(&b.body, face, MAX_NET_POINTS).map_err(|r| refused(cmd, &r))?;
        // A face picked twice in one call is shown once, as the last pick says.
        picks.retain(|(f, k)| !(k.body == b.name && *f == face));
        picks.push((face, NetPick { body: b.name.clone(), at, points: show.points, polygon: show.polygon }));
    }
    let was_on = !s.control_nets.is_empty();
    if add {
        // A face picked again is shown once, as this call says.
        let again = |k: &NetPick| {
            picks.iter().any(|(f, n)| {
                n.body == k.body && st.body(&k.body).and_then(|b| face_near(std::iter::once(b), k.at)).map(|(_, face)| face) == Some(*f)
            })
        };
        s.control_nets.retain(|k| !again(k));
    } else {
        s.control_nets.clear();
    }
    s.control_nets.extend(picks.into_iter().map(|(_, k)| k));
    s.status_slot(StatusId::ControlNet, true);
    if !was_on {
        s.status_activated(StatusId::ControlNet);
    }
    s.refresh_display();
    let nets = s.shown_nets();
    serde_json::to_value(InspectNetReply::Nets(ShownNets { nets, param_warnings: Vec::new() })).map_err(|e| bad(cmd, e.to_string()))
}

/// A shown net's pick, found again in `st`: its body and face, and the net. `None` when the body
/// is hidden, not drawn, gone, or its face no longer has a net.
fn pick_net<'a>(s: &Session, st: &'a solidcraft_doc::ModelState, k: &NetPick) -> Option<(&'a solidcraft_doc::ModelBody, usize, FaceNet)> {
    let b = st.body(&k.body).filter(|b| s.body_visible(&b.name) && s.display_opacity(&b.name) > 0.0)?;
    // The face as `show_nets` found it, by exact distance, not by the display mesh: near a planar
    // cap the mesh can put a point on a curved wall nearer the cap.
    let (_, face) = face_near(std::iter::once(b), k.at)?;
    let net = crate::kernel::nets::face_net(&b.body, face, MAX_NET_POINTS).ok()?;
    Some((b, face, net))
}

impl Session {
    /// What Control Net Analysis draws, one per face in [`Session::control_nets`] of a visible
    /// body drawn at all, its net read again from its picked point (so it follows the model). A
    /// pick whose body or face is gone, or no longer on a B-spline surface, draws nothing.
    pub fn control_net_overlay(&self) -> Vec<NetOverlay> {
        if self.control_nets.is_empty() {
            return Vec::new();
        }
        let Ok(st) = self.world_state() else { return Vec::new() };
        self.control_nets
            .iter()
            .filter_map(|k| pick_net(self, &st, k).map(|(_, _, net)| overlay(&net, NetShow { points: k.points, polygon: k.polygon })))
            .collect()
    }

    /// How many picked faces Control Net Analysis still has a body for: a deleted body's pick is
    /// not counted, a hidden body's is (its net comes back when the body is shown).
    pub(crate) fn control_net_face_count(&self) -> usize {
        if self.control_nets.is_empty() {
            return 0;
        }
        let Ok(st) = self.world_state() else { return self.control_nets.len() };
        self.control_nets.iter().filter(|k| st.body(&k.body).is_some()).count()
    }

    /// Each net Control Net Analysis shows now, as `inspect.control_net` reports it.
    fn shown_nets(&self) -> Vec<ShownNet> {
        let Ok(st) = self.world_state() else { return Vec::new() };
        self.control_nets
            .iter()
            .filter_map(|k| {
                let (b, face, net) = pick_net(self, &st, k)?;
                let drawn = overlay(&net, NetShow { points: k.points, polygon: k.polygon });
                Some(ShownNet {
                    body: b.name.clone(),
                    face,
                    face_name: face_name(b, face),
                    count: net.count.into(),
                    degree: net.degree.into(),
                    drawn_points: drawn.points.len(),
                    drawn_segments: drawn.segments.len(),
                })
            })
            .collect()
    }
}
