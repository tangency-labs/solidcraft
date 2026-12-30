//! The straight parts of `cmd/timeline_rebuild.rs` (#37754): a profile extruded once. What its
//! faces and dimensions are is [`cad_geom::prism`]'s and [`cad_geom::prism_rules`]'s; here they
//! get their names, and are drawn by commands.

use cad_geom::prism::{self, At, Curve, Part, Profile, Refused, Run, Side, Step, Why};
use cad_geom::prism_rules::{Dimension, Hold, Measure, Rule, Rules, Size};
use cad_geom::turned::{self, Support, Tolerance, Triangles};
use cad_values::{Plane, Vec2, Vec3};
use serde_json::json;
use solidcraft_kernel::Body;
use solidcraft_kernel::query::Query;

use super::{CUTS, FACET_SAG, Names, Shaped, Source, edge_points, flat, xyz};
use crate::params::bad;
use crate::schema::timeline_rebuild::{
    AxisCandidate, DimensionKind, MeshCut, MeshLand, MeshSupport, ProposedDimension, ProposedTimeline, SectionPlane, UnresolvedFace, UnresolvedWhy,
};
use crate::{Result, Session};

/// A straight part's profile, and what holds it.
pub(super) struct Straight {
    pub profile: Profile,
    pub rules: Rules,
    /// How near its surfaces are known.
    tol: Tolerance,
}

/// What a dimension of the proposal is: one of the profile's, or how far apart its ends are.
fn sizes(rules: &Rules) -> impl Iterator<Item = Option<&Dimension>> {
    rules.dimensions.iter().map(Some).chain([None])
}

fn loops_of(body: &Body, f: usize) -> Vec<Vec<Step>> {
    let query = Query::of(body);
    let step = |(e, along): (u32, bool)| {
        let mut points = edge_points(&query, e as usize);
        if !along {
            points.reverse();
        }
        Step { beside: query.edge_faces(e as usize).into_iter().find(|o| *o != f), points }
    };
    let edges = |l| if let solidcraft_kernel::api::topology::TopoLoop::Edges(edges) = l { edges } else { Vec::new() };
    query.face_loops(f).unwrap_or_default().into_iter().map(|l| edges(l).into_iter().map(step).collect()).collect()
}

fn candidate(run: &Run) -> AxisCandidate {
    AxisCandidate {
        origin: xyz(run.axis.origin),
        dir: xyz(run.axis.direction),
        share: run.share,
        ends: Some(run.stretch().map(xyz)),
        faces: run.faces(),
    }
}

/// The part read as one extrusion into `reply`; the share of its area explained as well.
pub(super) fn read(
    source: &Source,
    direction: Option<Vec3>,
    picked: &[Vec3],
    drive: &[String],
    reply: &mut ProposedTimeline,
    cmd: &str,
) -> Result<(Option<Straight>, f64)> {
    let Source { body, surfaces, faces, mesh, tol } = source;
    let runs = prism::suggest_runs(faces, tol);
    reply.axes = runs.iter().map(candidate).collect();
    let sag = if mesh.is_some() { FACET_SAG } else { 0.0 };
    let run = match direction {
        Some(d) => prism::run_along(faces, d, tol),
        None => runs.iter().find(|r| prism::holds_points(faces, r, picked, tol.length, sag)).cloned(),
    };
    let Some(run) = run else {
        reply.why = Some(
            match (direction, runs.is_empty()) {
                (Some(_), _) => "it has no flat face at each end of this direction",
                (None, true) => "it has no two parallel flat faces to run between",
                (None, false) => "it runs in no direction the faces picked are at the ends of, or round",
            }
            .into(),
        );
        return Ok((None, 0.0));
    };
    reply.axis = Some(candidate(&run));
    let own = solidcraft_doc::map_plane(&body.source_transform, &Plane::XY).unwrap_or(Plane::XY);
    let profile = match prism::profile(faces, &|f| loops_of(surfaces, f), &run, &own, None, tol) {
        Ok(profile) => profile,
        Err(open) => {
            reply.unresolved = unresolved(faces, &open.unresolved);
            reply.why = Some(
                match open.why {
                    Refused::NoEnds => "it has no flat face at each end of this direction",
                    Refused::Split => "one of its ends is more than one face",
                    Refused::Open => "the edges of its end are not all lines and arcs that walls stand on",
                    Refused::Many => "its profile has too many sides",
                }
                .into(),
            );
            return Ok((None, 0.0));
        }
    };
    reply.unresolved = unresolved(faces, &profile.unresolved);
    reply.profile = profile.drawn().iter().map(|l| l.iter().map(|p| flat(*p)).collect()).collect();
    reply.plane = Some(SectionPlane { origin: xyz(profile.frame.origin), x_dir: xyz(profile.frame.x), y_dir: xyz(profile.frame.y) });
    let open = || bad(cmd, format!("`{}`: no dimensions hold its profile", body.name));
    let first = profile.rules(&[], tol).ok_or_else(open)?;
    let mut asked = Vec::new();
    for id in drive {
        let known = |d: &&Dimension| id_of(&profile, Some(d.size)) == *id;
        asked.push(first.dimensions.iter().find(known).map(|d| d.size).ok_or_else(|| super::unknown(id, cmd))?);
    }
    let rules = if asked.is_empty() { first } else { profile.rules(&asked, tol).ok_or_else(open)? };
    if let Some((id, _)) = drive.iter().zip(&asked).find(|(_, s)| rules.dimensions.iter().any(|d| d.size == **s && !d.drives)) {
        return Err(bad(cmd, format!("`drive`: `{id}` follows from the others there")));
    }
    let straight = Straight { profile, rules, tol: *tol };
    reply.dimensions = straight.dimensions();
    reply.mesh = mesh.as_ref().map(|m| straight.mesh_support(m, &reply.dimensions));
    let thin = reply.mesh.as_ref().is_some_and(|m| !m.enough);
    let levels = straight.profile.unresolved.iter().filter(|(_, why)| *why == Why::Level).count();
    reply.why = if !reply.unresolved.is_empty() {
        let left = format!("{} of its {} faces are not explained by the profile", reply.unresolved.len(), faces.len());
        Some(match levels {
            0 => left,
            n => format!(
                "{left}, {n} of them a floor or step between the ends: cut the body there with Section Stack (mesh.section_stack) or Section Analysis (inspect.section)"
            ),
        })
    } else if thin {
        Some("the mesh has too few sides on a round to say it is round".into())
    } else {
        None
    };
    reply.ready = reply.why.is_none();
    let area = |of: &mut dyn Iterator<Item = &turned::Face>| of.map(|f| f.area).sum::<f64>();
    let left = area(&mut straight.profile.unresolved.iter().filter_map(|(f, _)| faces.get(*f)));
    let all = area(&mut faces.iter());
    Ok((Some(straight), if all > 0.0 { 1.0 - left / all } else { 0.0 }))
}

fn unresolved(faces: &[turned::Face], found: &[(usize, Why)]) -> Vec<UnresolvedFace> {
    let one = |&(face, why): &(usize, Why)| {
        let (why, covered) = match why {
            Why::Level => (UnresolvedWhy::Floor, None),
            Why::Tilted => (UnresolvedWhy::Oblique, None),
            Why::Kind => (UnresolvedWhy::OtherSurface, None),
            Why::Short(covered) => (UnresolvedWhy::Short, Some(covered)),
        };
        UnresolvedFace { face, why, covered, at: faces.get(face).and_then(|f| f.rim.first()).map(|p| xyz(*p)) }
    };
    found.iter().map(one).collect()
}

/// Which of its own sort a side is, from 1.
fn nth(profile: &Profile, at: At) -> usize {
    let sort = |s: &Side| match s.curve {
        Curve::Line => 0_u8,
        Curve::Arc { .. } => 1,
        Curve::Circle { .. } => 2,
    };
    let own = profile.side(at).map(sort);
    // The outer round is no hole.
    let before = |(a, s): &(At, &Side)| *a <= at && Some(sort(s)) == own && (own != Some(2) || a.0 > 0 || at.0 == 0);
    profile.sides().filter(before).count()
}

fn kind_of(profile: &Profile, size: Option<Size>) -> DimensionKind {
    let Some(size) = size else { return DimensionKind::Depth };
    let circle = profile.side(size.on).is_some_and(|s| matches!(s.curve, Curve::Circle { .. }));
    let line = profile.side(size.on).is_some_and(|s| matches!(s.curve, Curve::Line));
    match size.what {
        Measure::Width => DimensionKind::Width,
        Measure::Height => DimensionKind::Height,
        Measure::Straight if profile.runs_up(size.on) => DimensionKind::HeightStraight,
        Measure::Straight => DimensionKind::WidthStraight,
        Measure::Radius => DimensionKind::Corner,
        Measure::Diameter if size.on.0 == 0 => DimensionKind::Diameter,
        Measure::Diameter => DimensionKind::Bore,
        Measure::X | Measure::Y if line => DimensionKind::Wall,
        Measure::X if circle => DimensionKind::HoleX,
        Measure::Y if circle => DimensionKind::HoleY,
        Measure::X => DimensionKind::CornerX,
        Measure::Y => DimensionKind::CornerY,
        Measure::StartX => DimensionKind::PointX,
        Measure::StartY => DimensionKind::PointY,
    }
}

/// A dimension's name: of its side, whichever others drive.
fn id_of(profile: &Profile, size: Option<Size>) -> String {
    let n = size.map_or(1, |s| if matches!(s.what, Measure::StartX | Measure::StartY) { profile.number(s.on) + 1 } else { nth(profile, s.on) });
    match kind_of(profile, size) {
        DimensionKind::Width => "width".into(),
        DimensionKind::WidthStraight => "width_straight".into(),
        DimensionKind::Height => "height".into(),
        DimensionKind::HeightStraight => "height_straight".into(),
        DimensionKind::Depth => "depth".into(),
        DimensionKind::Diameter => "diameter".into(),
        DimensionKind::Corner => format!("corner_{n}"),
        DimensionKind::CornerX => format!("corner_{n}_x"),
        DimensionKind::CornerY => format!("corner_{n}_y"),
        DimensionKind::Bore => format!("hole_{n}"),
        DimensionKind::HoleX => format!("hole_{n}_x"),
        DimensionKind::HoleY => format!("hole_{n}_y"),
        DimensionKind::Wall => format!("wall_{n}"),
        DimensionKind::PointX => format!("point_{n}_x"),
        DimensionKind::PointY => format!("point_{n}_y"),
        // A turned part's.
        DimensionKind::Position | DimensionKind::Length => String::new(),
    }
}

impl Straight {
    /// The profile's dimensions and its depth, named: the whole sizes first.
    fn dimensions(&self) -> Vec<ProposedDimension> {
        let p = &self.profile;
        let one = |d: Option<&Dimension>| {
            let size = d.map(|d| d.size);
            let (measured, drives) = d.map_or((p.reach[1] - p.reach[0], true), |d| (d.measured, d.drives));
            ProposedDimension {
                id: id_of(p, size),
                kind: kind_of(p, size),
                measured,
                value: drives.then(|| turned::nominal(measured, self.tol.length)),
                drives,
                instead: d.and_then(|d| d.instead).map(|s| id_of(p, Some(s))),
                kept: false,
                faces: p.faces(size.map_or(Part::End(1), |s| Part::Side(s.on))),
                edge: size.and_then(|s| p.side(s.on)).map(|s| [flat(s.a), flat(s.b)]),
                line: d.map(|d| d.line.map(flat)),
            }
        };
        let mut all: Vec<ProposedDimension> = sizes(&self.rules).map(one).collect();
        all.sort_by_key(|d| match d.kind {
            DimensionKind::Width => 0,
            DimensionKind::WidthStraight => 1,
            DimensionKind::Height => 2,
            DimensionKind::HeightStraight => 3,
            DimensionKind::Depth => 4,
            _ => 5,
        });
        all
    }

    fn mesh_support(&self, mesh: &Triangles, dimensions: &[ProposedDimension]) -> MeshSupport {
        let support = prism::support(&self.profile, &mesh.corners, self.tol.length);
        let named = |at: At| {
            let faces = self.profile.faces(Part::Side(at));
            let round = |d: &&ProposedDimension| matches!(d.kind, DimensionKind::Corner | DimensionKind::Bore | DimensionKind::Diameter);
            dimensions.iter().filter(round).find(|d| d.faces == faces).map(|d| d.id.clone()).unwrap_or_default()
        };
        let land = |(at, s): &(At, Support)| MeshLand {
            dimension: named(*at),
            directions: s.directions,
            largest_gap_deg: s.gap.to_degrees(),
            rms_mm: s.rms,
            max_mm: s.most,
        };
        let cuts = prism::level_cuts(&self.profile, mesh, CUTS);
        let cut =
            |c: prism::LevelCut| MeshCut { angle_deg: None, at_mm: Some(c.at), max_off_mm: c.off.is_finite().then_some(c.off), covered: c.covered };
        MeshSupport {
            triangle_count: mesh.count(),
            lands: support.iter().map(land).collect(),
            cuts: cuts.into_iter().map(cut).collect(),
            enough: support.iter().all(|(_, s)| s.enough()),
        }
    }

    /// How far inside its rounds the mesh's facets lie.
    pub(super) fn sag(&self, mesh: &Triangles) -> f64 {
        let radius = |at: At| self.profile.side(at).and_then(|s| s.curve.round()).map_or(0.0, |(_, r)| r);
        prism::support(&self.profile, &mesh.corners, self.tol.length).iter().map(|(at, s)| s.sag(radius(*at))).fold(0.0, f64::max)
    }

    /// The same part read again after a change, in the same plane.
    pub(super) fn again(&self, body: &Body, faces: &[turned::Face], tol: Tolerance) -> Option<Straight> {
        let frame = self.profile.frame;
        let run = prism::run_along(faces, self.profile.direction(), &tol)?;
        let profile = prism::profile(faces, &|f| loops_of(body, f), &run, &frame, Some(&frame), &tol).ok()?;
        let same = profile.unresolved.is_empty().then_some(profile)?.ordered_as(&self.profile)?;
        Some(Straight { profile: same, rules: self.rules.clone(), tol })
    }

    /// It with its faces numbered as before a change.
    pub(super) fn renumbered(self, new: &dyn Fn(usize) -> Option<usize>) -> Option<Shaped> {
        Some(Shaped::Straight(Box::new(Straight { profile: self.profile.renumbered(new)?, ..self })))
    }

    /// What each dimension of this one is in `after`, the same part after a change, by name.
    pub(super) fn measured_in(&self, names: &Straight, after: &Straight) -> Option<Vec<(String, f64)>> {
        let one = |d: Option<&Dimension>| {
            let Some(d) = d else {
                let [a, b] = after.profile.reach;
                return Some(("depth".to_owned(), b - a));
            };
            let on = self.profile.face_in(d.size.on, &after.profile)?;
            Some((id_of(&names.profile, Some(d.size)), after.profile.measure(Size { on, ..d.size })?))
        };
        sizes(&names.rules).map(one).collect()
    }

    /// Draws and extrudes it with commands; the new body's name.
    pub(super) fn build(&self, made: &mut Session, names: &Names) -> Result<String> {
        let p = self.profile.squared(&self.tol);
        let id = |(l, k): At| format!("s{l}_{k}");
        let of = |l: usize| p.loops.get(l).map_or(1, Vec::len).max(1);
        // Lines first: an arc then takes its ends from them.
        let (lines, rounds): (Vec<_>, Vec<_>) = p.sides().partition(|(_, s)| matches!(s.curve, Curve::Line));
        let mut drawn: Vec<At> = Vec::new();
        for (at, s) in lines.into_iter().chain(rounds) {
            let n = of(at.0);
            let (before, after) = ((at.0, (at.1 + n - 1) % n), (at.0, (at.1 + 1) % n));
            let end = |o: At, which: &str, p: Vec2| if drawn.contains(&o) { json!(format!("{}.{which}", id(o))) } else { json!(flat(p)) };
            let (a, b) = (end(before, "end", s.a), end(after, "start", s.b));
            match s.curve {
                Curve::Line => made.execute("sketch.line", &json!({"points": [a, b], "ids": [id(at)], "infer": false, "connect": false}))?,
                Curve::Arc { centre, turn, .. } => made.execute(
                    "sketch.arc.center_point",
                    &json!({"center": flat(centre), "start": a, "end": b, "clockwise": turn < 0.0, "id": id(at), "connect": false}),
                )?,
                Curve::Circle { centre, radius } => made.execute(
                    "sketch.circle.center",
                    &json!({"center": flat(centre), "radius": format!("{radius} mm"), "id": id(at), "connect": false}),
                )?,
            };
            drawn.push(at);
        }
        for rule in &self.rules.rules {
            let start = |at: At| format!("{}.start", id(at));
            let (what, with) = match *rule {
                Rule::Horizontal(at) => ("horizontal", json!({"line": id(at)})),
                Rule::Vertical(at) => ("vertical", json!({"line": id(at)})),
                Rule::OnX(at) => ("collinear", json!({"a": id(at), "b": "x"})),
                Rule::OnY(at) => ("collinear", json!({"a": id(at), "b": "y"})),
                Rule::Collinear(a, b) => ("collinear", json!({"a": id(b), "b": id(a)})),
                Rule::Tangent(a, b) => ("tangent", json!({"a": id(a), "b": id(b)})),
                Rule::TouchX(at) => ("tangent", json!({"a": id(at), "b": "x"})),
                Rule::TouchY(at) => ("tangent", json!({"a": id(at), "b": "y"})),
                Rule::StartOnX(at) => ("coincident", json!({"a": start(at), "b": "x"})),
                Rule::StartOnY(at) => ("coincident", json!({"a": start(at), "b": "y"})),
            };
            made.execute(&format!("sketch.constraint.{what}"), &with)?;
        }
        // Those that drive before those that only measure.
        let (drive, follow): (Vec<&Dimension>, Vec<&Dimension>) = self.rules.dimensions.iter().partition(|d| d.drives);
        for d in drive.into_iter().chain(follow) {
            let own = id_of(&self.profile, Some(d.size));
            let curve = id(d.size.on);
            let from = if matches!(d.size.what, Measure::Width | Measure::X | Measure::StartX) { "y" } else { "x" };
            let mut dimension = match d.hold {
                Hold::Own => {
                    let kind = match d.size.what {
                        Measure::Radius => "radius",
                        Measure::Diameter => "diameter",
                        _ => "length",
                    };
                    json!({"entities": [curve], "type": kind})
                }
                Hold::Side => json!({"entities": [from, curve]}),
                Hold::Far => json!({"entities": [from, curve], "far": [curve]}),
                Hold::Centre => json!({"entities": [from, format!("{curve}.center")]}),
                Hold::Start => json!({"entities": [from, format!("{curve}.start")]}),
            };
            let name = names.of(&own);
            if d.drives {
                dimension["value"] = json!(name);
            } else {
                dimension["driven"] = json!(true);
                dimension["name"] = json!(name);
            }
            made.execute("sketch.dimension", &dimension)?;
        }
        made.execute("sketch.finish", &json!({}))?;
        let extrude = json!({"sketch": names.sketch, "distance": names.of("depth"), "operation": "new"});
        super::made_body(&made.execute("solid.extrude", &extrude)?)
    }
}
