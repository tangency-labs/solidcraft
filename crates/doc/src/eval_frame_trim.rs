//! General Trim/Extend on frame members. The parent owns all ordinary frame layout, including
//! pairs, auto corners, crossings, fitting and coping. A trim rebuilds an unjointed member from its
//! stock between its two end planes. A jointed member (a corner type, Fit Ends or Coped) is cut
//! where it is instead, so its other end keeps its corner cut, cope or fit ([`recut`]).

use super::*;
use crate::frame::{MemberRecord, Side, TrimEnd, TrimMemberRef, TrimTarget};
use crate::frame_corners::EndCut;
use kernel::Body;
use solidcraft_feature_frames::frame_data::{self as data, MemberData};
use solidcraft_feature_frames::frames_api::{MemberRefusal, TrimRefusal, TrimTarget as Target};

/// The members a `FrameMember` feature lays out, before they are built.
pub(super) struct Layout {
    pub members: Vec<Laid>,
}

/// One member laid out: its line and the plane of its section at the line's start.
pub(super) struct Laid {
    pub id: String,
    /// The section's plane at the line's start (the profile's own origin at its origin), its x × y
    /// along the line.
    pub plane: Plane,
    pub region: Region2,
    /// The member as the kernel lays it out, for its middle line, ends and trims.
    pub member: MemberData,
}

impl Layout {
    fn member(&self, line: &str) -> Option<&Laid> {
        self.members.iter().find(|m| m.id == line)
    }
}

impl Laid {
    /// The line through the middle of the section's bounding box, and where each end of `ends`
    /// crosses it (the kernel's).
    fn axis(&self, ends: &[Option<Plane>; 2]) -> Result<data::Axis> {
        solidcraft_feature_frames::frames_route::member_axis(&self.member, ends).map_err(|why| refused(&self.id, why))
    }
}

/// The kernel's refusal of the member on line `line`, worded.
fn refused(line: &str, why: MemberRefusal) -> DocError {
    use MemberRefusal as R;
    DocError::Invalid(match why {
        R::Degenerate => format!("line `{line}` has no length"),
        R::RunsAlong => format!("the end of the member on line `{line}` runs along it"),
        R::WrongWay => format!("the member on line `{line}`: an end plane faces the wrong way"),
        R::TooFar => format!("the member on line `{line}` would reach more than {} mm", solidcraft_feature_frames::frames_route::FRAME_MAX_REACH),
        R::EndsCross => format!("trimming leaves nothing of the member on line `{line}` (its ends cross)"),
        R::FacesAway => format!("a side faces away from the member on line `{line}`"),
    })
}

/// A trim's end choice as the kernel's.
fn end_choice(end: TrimEnd) -> data::End {
    match end {
        TrimEnd::Auto => data::End::Nearer,
        TrimEnd::Start => data::End::Start,
        TrimEnd::End => data::End::End,
    }
}

/// A member's side as the kernel's.
fn side_choice(side: Side) -> data::Side {
    match side {
        Side::Right => data::Side::Right,
        Side::Left => data::Side::Left,
        Side::Top => data::Side::Top,
        Side::Bottom => data::Side::Bottom,
    }
}

/// Whether the member on `line` of a feature of `kind` is stock with no corner cuts: its body is
/// as [`build`] makes it. Anything else may be notched where its tubes overlap, and a piece of a
/// line split where tubes cross (`L>X`) is only part of its line.
fn unjointed(kind: &FeatureKind, line: &str) -> bool {
    !line.contains('>')
        && matches!(kind, FeatureKind::FrameMember { corner, corners, fit_ends: false, coped: false, .. }
            if corner.is_none() && corners.is_empty())
}

/// Use the parent's actual section and orientation, including point pairs and
/// per-member rotation. Its unmodified section avoids recursive Trim lookup.
fn laid_member(doc: &Document, vals: &BTreeMap<String, Value>, f: &Feature, st: &ModelState, line: &str) -> Result<Laid> {
    let (plane, _, region, _) = super::untrimmed_member_section(doc, vals, f, st, line)?;
    let (segments, ..) = super::segments(doc, vals, f, st)?;
    // A piece of a line split where tubes cross (`L>X`) is laid along its line L.
    let (_, a, b) = segments
        .iter()
        .filter(|s| line.strip_prefix(s.0.as_str()).is_some_and(|x| x.is_empty() || x.starts_with('>')))
        .max_by_key(|s| s.0.len())
        .ok_or_else(|| DocError::Unknown(format!("line `{line}` of {}", f.name)))?;
    // A butt cut square to the line moves the section's plane to the cut: the member is laid from
    // the line's start, its ends cut where they are.
    let along = Plane::from_normal(*a, *b - *a).ok_or_else(|| DocError::Invalid(format!("line `{line}` has no length")))?;
    let plane = Plane::new(plane.origin - along.normal() * along.height(plane.origin), plane.x, plane.y)
        .ok_or_else(|| DocError::Invalid(format!("line `{line}`: no plane square to it")))?;
    // Reuse the PR's exact section-bound query; no sampled mesh decisions.
    let mut lo = Vec2::new(f64::INFINITY, f64::INFINITY);
    let mut hi = Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY);
    for body in kernel::extrude(&Plane::XY, std::slice::from_ref(&region), 0.0, 1.0)? {
        let bounds = body.exact_bounds()?;
        lo = Vec2::new(lo.x.min(bounds.min.x), lo.y.min(bounds.min.y));
        hi = Vec2::new(hi.x.max(bounds.max.x), hi.y.max(bounds.max.y));
    }
    let member = solidcraft_feature_frames::frames_route::member_along(&plane, *a, *b, lo, hi).map_err(|why| refused(line, why))?;
    Ok(Laid { id: line.to_string(), plane, region, member })
}

/// The parent keeps its four-field End Cap contract. Only actual general trims
/// change the start and length; ordinary auto-frame open-end rules pass through.
pub(super) fn section(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    f: &Feature,
    st: &ModelState,
    line: &str,
    original: (Plane, f64, Region2, [bool; 2]),
) -> Result<(Plane, f64, Region2, [bool; 2])> {
    let Some(record) = st.frame_members.iter().rev().find(|m| m.feature == f.id && m.line == line && m.ends.iter().any(Option::is_some)) else {
        return Ok(original);
    };
    let laid = laid_member(doc, vals, f, st, line)?;
    let axis = laid.axis(&record.ends)?;
    let plane = Plane::new(laid.plane.origin + laid.member.dir * axis.t0, laid.plane.x, laid.plane.y)
        .ok_or_else(|| DocError::Invalid("the trimmed member's section is degenerate".into()))?;
    Ok((plane, axis.length, original.2, original.3))
}

/// Build a member: its section run along its line, each end square at the line's end or cut in
/// its plane (`ends`, normals out of the member).
fn build(m: &Laid, ends: &[Option<Plane>; 2], (feature, kernel_order): (u64, bool)) -> Result<Traced> {
    // The extrusion range, and which ends are then cut at a slant (the kernel's: the ends must
    // leave the whole section between them).
    let data::Extent { from, to, cut: [s_cut, e_cut] } =
        solidcraft_feature_frames::frames_route::member_extent(&m.member, ends).map_err(|why| refused(&m.id, why))?;
    let mut bodies = kernel::extrude(&m.plane, std::slice::from_ref(&m.region), from, to)?;
    let body = match (bodies.pop(), bodies.is_empty()) {
        (Some(body), true) => body,
        _ => return Err(DocError::Invalid(format!("the member on line `{}` is not one solid", m.id))),
    };
    // Start from the extrusion's original numbered roles, before a boolean can reorder its
    // faces. Cut caps take the role of the cap they replace; surviving sides follow history.
    let caps = [false, true].map(|high| {
        body.history().and_then(|h| {
            h.faces.iter().position(|face| face.origins.iter().any(|o| matches!(o, kernel::history::FaceOrigin::Cap { end } if *end == high)))
        })
    });
    // Each face numbered by what it was built from, as Frame Member numbers it (#23812), where
    // the history says so; else, and for a member without `Feature::section_face_order`, by the
    // kernel's order.
    let segments = std::iter::once(&m.region.outer).chain(&m.region.holes).map(|l| l.segs.len()).sum();
    let numbers = if kernel_order { None } else { crate::lineage::section_numbers(&body, segments) };
    let number = |k: usize| numbers.as_ref().and_then(|n| n.get(k).copied()).unwrap_or(k);
    let caps = caps.map(|cap| cap.map(number));
    // A marked member's faces are named after its line too, as Frame Member names them.
    let role = |r: String| if kernel_order { r } else { format!("{}:{r}", m.id) };
    let mut body = match &numbers {
        Some(n) => crate::lineage::numbered_rebuilt_as(body, feature, &n.iter().map(|k| role(format!("face:{k}"))).collect::<Vec<_>>()),
        None => crate::lineage::numbered_rebuilt(body, feature),
    };
    for ((end, cut), cap) in ends.iter().zip([s_cut, e_cut]).zip(caps) {
        if let (Some(pl), true) = (end, cut) {
            // Keep the side the normal points away from. The half-space tool's end cap is
            // the cut face, with the replaced member cap's name.
            let (part, tool) = kernel::half_space(&body.body, pl, false)?;
            let part = part.ok_or_else(|| DocError::Invalid(format!("trimming leaves nothing of the member on line `{}`", m.id)))?;
            let cap = cap.ok_or_else(|| DocError::Invalid("the member's end face has no construction identity".into()))?;
            let roles = crate::lineage::ProfileRoles {
                sketch: None,
                region: None,
                caps: [None, Some(role(format!("face:{cap}")))],
                cap_synonyms: Default::default(),
                thin: None,
            };
            let tool = roles.tool(tool, None).rebuilt(feature);
            body = Traced::step(part, &[&body, &tool]);
            if body.lineage.is_none() {
                return Err(DocError::Invalid("the trimmed member's face identities could not be preserved".into()));
            }
        }
    }
    Ok(body)
}

/// The record of a member just built.
pub(super) fn record(feature: u64, line: &str, body: &str, ends: [Option<Plane>; 2], built: &Body) -> MemberRecord {
    MemberRecord { feature, line: line.to_string(), body: body.to_string(), ends, built: Some(built.clone()), trimmed: [false; 2] }
}

/// Each end of the member `rec`, laid as `laid`, as a trim starts from it (normals out of the member):
/// its record's plane, else as its Frame Member finished it ([`ModelState::member_ends`]): a corner's
/// plane (a mitre, a butt), square at its line's end, or for an end that is no plane (coped or fitted
/// to the tube it meets, or where a tube split the line into pieces) or a square end of a piece of a
/// line (which may lie inside the line), square at the body's own tip.
fn current_ends(st: &ModelState, rec: &MemberRecord, laid: &Laid) -> [Option<Plane>; 2] {
    let finished = st.member_ends(rec.feature).iter().find(|e| e.body == rec.body).map(|e| e.ends);
    // How far the body reaches along its line, from the line's start: measured only for an end that needs it.
    let levels = std::cell::OnceCell::new();
    let levels = || *levels.get_or_init(|| st.body(&rec.body).and_then(|b| kernel::levels_along(&b.body, &laid.plane).ok()));
    let dir = laid.member.dir;
    let mut ends = rec.ends;
    for (k, (end, finished)) in ends.iter_mut().zip(finished.into_iter().flatten()).enumerate() {
        if end.is_some() {
            continue;
        }
        *end = match finished {
            EndCut::Square if !rec.line.contains('>') => None,
            EndCut::Plane { origin, normal } => Plane::from_normal(origin, -normal),
            EndCut::Square | EndCut::Coped | EndCut::Fitted => levels().and_then(|[lo, hi]| {
                let (level, out) = if k == 0 { (lo, -dir) } else { (hi, dir) };
                Plane::from_normal(laid.plane.origin + dir * level, out)
            }),
        };
    }
    ends
}

/// `body`, a jointed member laid as `laid` with its ends now `current`, with its end `k` (0: the
/// start, 1: the end) moved to `end` (normal out of the member), the rest of it as it is: cut in
/// `end` where the member reaches past it and the whole new end lies within it, else the half nearer
/// that end replaced by stock run out to it (a slanted end may need both: the stock ends in it), the
/// stock kept inside the other end's cut. ponytail: extending loses a notch in the half it replaces
/// (where a tube overlaps it).
fn recut(laid: &Laid, current: &[Option<Plane>; 2], end: Plane, k: usize, body: Traced, feature: (u64, bool), name: &str) -> Result<Traced> {
    let keep = |t: Traced, what: &str| -> Result<Traced> {
        if t.lineage.is_none() {
            return Err(DocError::Invalid(format!("the trimmed member's face identities could not be preserved ({what})")));
        }
        Ok(t)
    };
    let axis = laid.axis(current)?;
    let dir = laid.member.dir;
    let mid = axis.centre + dir * ((axis.t0 + axis.t1) / 2.0);
    // Out of the half kept, towards the end that moves.
    let out = if k == 0 { -dir } else { dir };
    let degenerate = || DocError::Invalid("the member's middle plane is degenerate".into());
    let towards = Plane::from_normal(mid, out).ok_or_else(degenerate)?;
    let back = Plane::from_normal(mid, -out).ok_or_else(degenerate)?;
    // The stock from the middle out to the new end, kept inside the other end's cut: on a member shorter than its
    // section is wide, a mitre there reaches past the middle.
    let halves = if k == 0 { [Some(end), Some(back)] } else { [Some(back), Some(end)] };
    let make_stock = || -> Result<Traced> {
        let stock = build(laid, &halves, feature)?;
        Ok(match current.get(1 - k).copied().flatten() {
            Some(other) => match kernel::half_space(&stock.body, &other, false)? {
                (Some(part), tool) => Traced::step(part, &[&stock, &crate::lineage::numbered_tool(tool)]),
                (None, _) => return Err(DocError::Invalid(format!("`{name}` has no length left between its ends"))),
            },
            None => stock,
        })
    };
    // None where it can't be made, as where the new end lies short of the middle: there is no stock to add, only a
    // cut (extending makes it again, to say why).
    let stock = make_stock().ok();
    // Cut where it reaches past the end and the new end lies wholly within it (the stock reaches nowhere past the
    // end it has now); else extend. No boolean where boxes or vertices tell.
    let now = match current.get(k).copied().flatten() {
        Some(now) => now,
        None => Plane::from_normal(axis.centre + dir * if k == 0 { axis.t0 } else { axis.t1 }, out).ok_or_else(degenerate)?,
    };
    let within = match &stock {
        Some(stock) => !kernel::reaches_past_plane(&stock.body, &now, 1e-6)?,
        None => true,
    };
    if within && kernel::reaches_past_plane(&body.body, &end, 1e-6)? {
        let (part, tool) = kernel::half_space(&body.body, &end, false)?;
        let part = part.ok_or_else(|| DocError::Invalid(format!("trimming leaves nothing of `{name}`")))?;
        let tool = crate::lineage::numbered_tool(tool);
        return keep(Traced::step(part, &[&body, &tool]), "cut");
    }
    let (kept, tool) = kernel::half_space(&body.body, &towards, false)?;
    let kept = kept.ok_or_else(|| DocError::Invalid(format!("`{name}` has nothing at its middle")))?;
    let tool = crate::lineage::numbered_tool(tool);
    let kept = keep(Traced::step(kept, &[&body, &tool]), "kept half")?;
    // Short of the middle and reaching nowhere past it: the build says why it can't be made.
    let stock = match stock {
        Some(stock) => stock,
        None => make_stock()?,
    };
    let joined = kernel::boolean(&kept.body, &stock.body, BoolOp::Union)?
        .filter(|b| b.lumps().is_ok_and(|l| l.len() == 1))
        .ok_or_else(|| DocError::Invalid(format!("extending `{name}` doesn't give one solid")))?;
    keep(Traced::step(joined, &[&kept, &stock]), "extended")
}

/// A member a trim reads: its record in the model, the feature that lays it out and its place there.
struct Found {
    record: usize,
    feature: u64,
    name: String,
}

/// What a trim cuts to: a side of a member, a plane, a point or a line (its point and unit
/// direction), or a body a member's end is coped to.
#[allow(clippy::large_enum_variant)] // Cope holds a whole body; a trim reads a few tools once per rebuild
enum Tool {
    Member { at: Found, side: Option<Side> },
    Plane(Plane),
    Point(Vec3),
    Line(Vec3, Vec3),
    Cope(Box<Cope>),
}

/// A body an end is coped to: cut by the surface of its face `face` (extended), or, with no
/// face, by the whole body (a solid cut out of the member, a surface body cutting it).
struct Cope {
    body: Body,
    face: Option<usize>,
    /// The body's name in the model.
    source: String,
    /// What the target is called in refusals.
    name: String,
}

/// Evaluate a `FrameTrim` feature: rebuild each member with the end that meets each target moved
/// to it, `gap` short of it. The member keeps its body's name and its record.
pub(super) fn trim(doc: &Document, vals: &BTreeMap<String, Value>, f: &Feature, st: &mut ModelState, warning: &mut Option<String>) -> Result<()> {
    let FeatureKind::FrameTrim { members, to, end, gap } = &f.kind else {
        return Err(DocError::Invalid("not a frame trim feature".into()));
    };
    if members.is_empty() || members.len() > MAX_MEMBERS {
        return Err(DocError::Invalid(format!("a trim takes 1…{MAX_MEMBERS} members")));
    }
    if to.is_empty() || to.len() > frame::MAX_TRIM_TARGETS {
        return Err(DocError::Invalid(format!("a trim takes 1…{} targets", frame::MAX_TRIM_TARGETS)));
    }
    let gap = match gap {
        Some(e) => val(vals, e, Kind::Length)?,
        None => 0.0,
    };
    if !(0.0..=frame::MAX_TRIM_GAP).contains(&gap) {
        return Err(DocError::Invalid(format!("the gap must be 0…{} mm", frame::MAX_TRIM_GAP)));
    }
    // Copes (to a body or a face's surface) move their target by the gap only when the trim
    // offsets at all: the one test a saved trim's offset family is required by.
    let offset_by = frame::trim_offsets(to, gap).then_some(gap);
    // Each member feature laid out once.
    let mut layouts: BTreeMap<u64, Layout> = BTreeMap::new();
    // Points and lines are found as a Frame Member's pairs find theirs: in this feature's frame.
    let refs = to.iter().any(|t| matches!(t, TrimTarget::Point { .. } | TrimTarget::Line { .. } | TrimTarget::Surface { .. }));
    // In a block: the state they are found in borrows the model, which the members are then built into.
    let tools = {
        let cst = if refs { Some(crate::eval::construction_state(doc, st, f.component)?) } else { None };
        let ctx = cst.as_ref().map(|cst| crate::construct::Ctx { doc, vals, st: cst, depth: 0, component: f.component });
        to.iter()
            .map(|t| match t {
                TrimTarget::Member { member, side } => Ok(Tool::Member { at: find(doc, vals, f, st, &mut layouts, member)?, side: *side }),
                TrimTarget::Plane { plane } => Ok(Tool::Plane(target_plane(doc, vals, f, st, plane, warning)?)),
                TrimTarget::Point { point } => {
                    let ctx = ctx.as_ref().ok_or_else(|| DocError::Invalid("trim reference state".into()))?;
                    let q = crate::construct::point(ctx, &point.0).map_err(|e| DocError::Invalid(format!("the point to trim to is gone ({e})")))?;
                    if !q.is_finite() {
                        return Err(DocError::Invalid("the point to trim to is not a finite point".into()));
                    }
                    Ok(Tool::Point(q))
                }
                TrimTarget::Line { line } => {
                    let ctx = ctx.as_ref().ok_or_else(|| DocError::Invalid("trim reference state".into()))?;
                    // A round edge would give its axis: only a straight one is a line.
                    if matches!(line.0, crate::construct::GeoRef::Edge { .. }) {
                        crate::construct::straight_direction(doc, vals, ctx.st, &line.0)
                            .map_err(|e| DocError::Invalid(format!("the edge to trim to is not a straight line ({e})")))?;
                    }
                    let (at, along) =
                        crate::construct::line(ctx, &line.0).map_err(|e| DocError::Invalid(format!("the line to trim to is gone ({e})")))?;
                    Ok(Tool::Line(at, along))
                }
                TrimTarget::Surface { surface } => {
                    let ctx = ctx.as_ref().ok_or_else(|| DocError::Invalid("trim reference state".into()))?;
                    let (b, face) = crate::construct::face_pick(ctx.st, &surface.0)
                        .map_err(|e| DocError::Invalid(format!("the face to trim to is gone ({e})")))?;
                    Ok(Tool::Cope(Box::new(Cope {
                        body: b.body.clone(),
                        face: Some(face),
                        source: b.name.clone(),
                        name: format!("the face of `{}`", b.name),
                    })))
                }
                TrimTarget::Body { body } => {
                    let b = st.body(&body.0).ok_or_else(|| DocError::Unknown(format!("body `{}`", body.0)))?;
                    if b.body.is_mesh() {
                        return Err(DocError::Invalid(format!("not supported yet: trimming to the mesh body `{}`", b.name)));
                    }
                    Ok(Tool::Cope(Box::new(Cope { body: b.body.clone(), face: None, source: b.name.clone(), name: format!("`{}`", b.name) })))
                }
            })
            .collect::<Result<Vec<_>>>()?
    };
    let mut seen = HashSet::new();
    for r in members {
        if !seen.insert(r) {
            return Err(DocError::Invalid(format!("member `{}` of {} is listed twice", r.line, doc.feature_label(r.feature.0))));
        }
        let m = find(doc, vals, f, st, &mut layouts, r)?;
        let rec = st.frame_members.get(m.record).cloned().ok_or_else(|| DocError::Invalid("member record".into()))?;
        let lay = layouts.get(&m.feature).ok_or_else(|| DocError::Invalid("member layout".into()))?;
        let laid = lay.member(&rec.line).ok_or_else(|| DocError::Unknown(format!("line `{}` of {}", rec.line, doc.feature_label(r.feature.0))))?;
        let current = current_ends(st, &rec, laid);
        // Its own ends are checked before its targets, as they always were.
        laid.axis(&current)?;
        // A member target's ends as they are now, as its own.
        let target_ends: Vec<[Option<Plane>; 2]> = tools
            .iter()
            .map(|t| match t {
                Tool::Member { at, .. } => st
                    .frame_members
                    .get(at.record)
                    .and_then(|r| Some(current_ends(st, r, layouts.get(&at.feature)?.member(&r.line)?)))
                    .unwrap_or([None, None]),
                _ => [None, None],
            })
            .collect();
        // The targets as the trim workflow takes them: a member (its layout and its ends as they
        // are now) or a plane; copes are made after (`index`: each kernel target's tool).
        let mut targets = Vec::with_capacity(tools.len());
        let mut index = Vec::with_capacity(tools.len());
        for (k, tool) in tools.iter().enumerate() {
            if matches!(tool, Tool::Cope(_)) {
                continue;
            }
            index.push(k);
            targets.push(match tool {
                Tool::Member { at, side } => {
                    if at.record == m.record {
                        return Err(DocError::Invalid(format!("`{}` can't be trimmed to itself", m.name)));
                    }
                    let tr = st.frame_members.get(at.record).ok_or_else(|| DocError::Invalid("member record".into()))?;
                    let tl = layouts.get(&at.feature).ok_or_else(|| DocError::Invalid("member layout".into()))?;
                    let tm = tl.member(&tr.line).ok_or_else(|| DocError::Unknown(format!("line `{}`", tr.line)))?;
                    let ends = target_ends.get(k).ok_or_else(|| DocError::Invalid("member target".into()))?;
                    Target::Member { member: &tm.member, ends, side: side.map(side_choice) }
                }
                Tool::Plane(pl) => Target::Plane(pl),
                Tool::Point(at) => Target::Point(*at),
                Tool::Line(at, along) => Target::Line { at: *at, along: *along },
                // Skipped above: made after the kernel's cuts.
                Tool::Cope(_) => continue,
            });
        }
        let tool_of = |k: usize| index.get(k).copied().unwrap_or(k);
        let cuts = if targets.is_empty() {
            [None, None]
        } else {
            solidcraft_feature_frames::frames_route::trim_member(&laid.member, &current, end_choice(*end), &targets, gap).map_err(
                |why| match why {
                    TrimRefusal::Member { target: None, why } => refused(&rec.line, why),
                    TrimRefusal::Member { target: Some(k), why } => match (tools.get(tool_of(k)), why) {
                        (Some(Tool::Member { at, .. }), MemberRefusal::FacesAway) => {
                            DocError::Invalid(format!("that side of `{}` faces away from the member trimmed to it", at.name))
                        }
                        (Some(Tool::Member { at, .. }), why) => refused(st.frame_members.get(at.record).map_or("", |r| r.line.as_str()), why),
                        (Some(Tool::Line(..)), MemberRefusal::RunsAlong) => {
                            DocError::Invalid(format!("the line runs along `{}`, so it gives no end: pick a line across it", m.name))
                        }
                        (_, why) => refused(&rec.line, why),
                    },
                    TrimRefusal::SameEnd { first, second, end } => DocError::Invalid(format!(
                        "targets {} and {} both trim the {} of `{}` (trim them in separate features)",
                        tool_of(first) + 1,
                        tool_of(second) + 1,
                        if end == 0 { "start" } else { "end" },
                        m.name
                    )),
                    TrimRefusal::MeetsNone => DocError::Invalid(format!("`{}` meets none of the targets", m.name)),
                },
            )?
        };
        let mut moved = cuts.map(|c| c.is_some());
        let mut ends = current;
        for (e, cut) in ends.iter_mut().zip(cuts) {
            if let Some(cut) = cut {
                *e = Some(Plane::from_normal(cut.origin, cut.normal).ok_or_else(|| DocError::Invalid("the cut plane is degenerate".into()))?);
            }
        }
        let copes: Vec<&Cope> = tools.iter().filter_map(|t| if let Tool::Cope(c) = t { Some(c.as_ref()) } else { None }).collect();
        // Each coped end is run on past its target, then cut there ([`cope`]). The record keeps the
        // ends as they were before: a coped end is no plane.
        let before = ends;
        let mut runs = Vec::with_capacity(copes.len());
        for c in copes {
            if rec.body == c.source {
                return Err(DocError::Invalid(format!("`{}` can't be trimmed to itself", m.name)));
            }
            // shortcut: a face's run-on is measured from its whole body's box; take the face's own box once the kernel gives one.
            let b = c.body.exact_bounds()?;
            // The run-on reaches past the target grown by the gap.
            let grow = Vec3::new(gap, gap, gap);
            let run = solidcraft_feature_frames::frames_route::member_run_on(
                &laid.member,
                &ends,
                end_choice(*end),
                b.min - grow,
                b.max + grow,
                laid.region.interior_point(),
            )
            .map_err(|why| refused(&rec.line, why))?;
            if std::mem::replace(moved.get_mut(run.which).ok_or_else(|| DocError::Invalid("member end".into()))?, true) {
                return Err(DocError::Invalid(format!(
                    "two targets both trim the {} of `{}` (trim them in separate features)",
                    if run.which == 0 { "start" } else { "end" },
                    m.name
                )));
            }
            if let Some(slot) = ends.get_mut(run.which) {
                *slot =
                    Some(Plane::from_normal(run.cut.origin, run.cut.normal).ok_or_else(|| DocError::Invalid("the cut plane is degenerate".into()))?);
            }
            runs.push((c, run));
        }
        let kernel_order = doc.feature(rec.feature).is_none_or(|f| !f.section_face_order);
        // An unjointed member is its stock: rebuilt between its ends. A jointed one is cut where it
        // is, end by end, so what its frame cut elsewhere stays.
        let mut body = if doc.feature(rec.feature).is_some_and(|mf| unjointed(&mf.kind, &rec.line)) {
            build(laid, &ends, (rec.feature, kernel_order))?
        } else {
            let mut body = st.body(&rec.body).ok_or_else(|| DocError::Unknown(format!("body `{}`", rec.body)))?.traced();
            for (k, (moved, end)) in moved.iter().zip(ends).enumerate() {
                if let (true, Some(end)) = (moved, end) {
                    body = recut(laid, &current, end, k, body, (rec.feature, kernel_order), &m.name)?;
                }
            }
            body
        };
        for (c, run) in &runs {
            body = cope(body, c, offset_by, run.cut.normal, run.keep, run.past, &m.name)?;
        }
        let i = st.bodies.iter().position(|b| b.name == rec.body).ok_or_else(|| DocError::Unknown(format!("body `{}`", rec.body)))?;
        let Some(mb) = st.bodies.get(i) else { return Err(DocError::Unknown(format!("body `{}`", rec.body))) };
        let mut made = record(rec.feature, &rec.line, &rec.body, if runs.is_empty() { ends } else { before }, &body.body);
        // A coped end is no plane: rebuilt from the ends, the member would lose it, so it reads as
        // changed, and a later trim of it is refused as one of a changed member is.
        if !runs.is_empty() {
            made.built = None;
        }
        made.trimmed = [rec.trimmed[0] || moved[0], rec.trimmed[1] || moved[1]];
        // Its faces keep the names the member feature gave them, so what later features picked
        // on it stays picked.
        let mut rebuilt = ModelBody::traced_new(mb.name.clone(), body, mb.feature);
        // Trimming preserves this physical member, which later gusset/plate attachments identify.
        rebuilt.frame_member_line = mb.frame_member_line.clone();
        if let (Some(slot), Some(r)) = (st.bodies.get_mut(i), st.frame_members.get_mut(m.record)) {
            *slot = rebuilt;
            *r = made;
        }
    }
    Ok(())
}

/// `member` coped to `c`: cut by its face's surface (extended), or by the whole body (a solid cut
/// out, a surface body cutting it), keeping the piece that holds `keep`. Refused when the target
/// does not cut across the member (the piece kept still holds `past`, in the run-on material past
/// the target) or leaves nothing at `keep`. `offset_by` is the weld gap when the trim offsets its
/// targets ([`frame::trim_offsets`]), `None` otherwise.
fn cope(member: Traced, c: &Cope, offset_by: Option<f64>, out: Vec3, keep: Vec3, past: Vec3, name: &str) -> Result<Traced> {
    let across = || DocError::Invalid(format!("{} doesn't cut across `{name}`: it must reach across the member's whole section", c.name));
    // With a gap, the target moved `gap` towards the member: a face's or a surface body's offset
    // sheet on the side of the piece kept, a solid grown all round.
    let offset = |gap: f64| -> Result<(Body, Option<usize>)> {
        if c.face.is_none() && !c.body.is_surface() {
            return Ok((kernel::offset_tool(&c.body, None, gap, None)?, None));
        }
        let faces = match c.face {
            Some(face) => vec![face],
            None => (0..c.body.face_count()).collect(),
        };
        let tol = (c.body.size() * 1e-4).clamp(1e-4, 1.0);
        let sheet = kernel::offset_surface(&c.body, &faces, gap, tol)?;
        // Each face's offset follows its surface's normal: the sheet is rebuilt on the other
        // side when it lands further from the piece kept than the target is.
        let sheet = match (sheet.nearest_face(keep), c.body.nearest_face(keep)) {
            (Some((moved, _)), Some((was, _))) if moved > was => kernel::offset_surface(&c.body, &faces, -gap, tol)?,
            _ => sheet,
        };
        Ok((sheet, c.face.map(|_| 0)))
    };
    let solid = c.face.is_none() && !c.body.is_surface();
    // More solids cut from the member with the target (a solid's fallback below).
    let mut also = Vec::new();
    let grown;
    let (body, face) = if let Some(gap) = offset_by {
        let offset = match offset(gap) {
            Ok(g) => Some(g),
            // A solid that can't be grown (a channel's root rounds) is cut again by copies of
            // itself moved out off its flat faces and the corners between them
            // ([`solidcraft_feature_frames::frames_route::cope_gap_moves`]): together the gap off every flat face,
            // whichever way the member meets it.
            Err(_) if solid => {
                let normals: Vec<[f64; 3]> =
                    (0..c.body.face_count()).filter_map(|f| c.body.face_plane_normal(f).ok().flatten().map(|n| n.value)).collect();
                for [x, y, z] in solidcraft_feature_frames::frames_route::cope_gap_moves(&normals, gap) {
                    also.push(kernel::transform(&c.body, Vec3::new(x, y, z), Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), 0.0)?);
                }
                (!also.is_empty()).then(|| (c.body.clone(), None))
            }
            Err(_) => None,
        };
        grown = match offset {
            Some(g) => g,
            // A face or a surface that can't be offset, or a solid with no flat face, is moved
            // back along the member by the gap: the gap where it meets the member square, less at
            // a slant.
            None => {
                let back = Vec3::new(-out.x * gap, -out.y * gap, -out.z * gap);
                (kernel::transform(&c.body, back, Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), 0.0)?, c.face)
            }
        };
        (&grown.0, grown.1)
    } else {
        (&c.body, c.face)
    };
    let (cut, pieces) = match face {
        Some(face) => {
            let pieces = kernel::split_body(&member.body, &kernel::SplitTool::Face { body, face })?;
            (member, pieces)
        }
        None if body.is_surface() => {
            // Offset across a sharp corner, a surface body's faces move apart into two separate sheets that the
            // kernel's split refuses (#35163): the target moved back along the member cuts instead, when that
            // gives the gap. The kernel gives no typed error to tell this refusal from another, so otherwise
            // the first error is the one returned.
            let split = match kernel::split_body_by_sheet_where_it_cuts(&member.body, body, 0) {
                Err(first) => match offset_by {
                    Some(gap) if c.face.is_none() => Some(split_moved_back(&member.body, &c.body, out, keep, gap).ok_or(first)?),
                    _ => return Err(first.into()),
                },
                Ok(split) => split,
            };
            (member, split.ok_or_else(across)?)
        }
        None => {
            let mut left = member;
            for tool in std::iter::once(body).chain(&also) {
                let tool = crate::lineage::numbered_tool(tool.clone());
                let cut = kernel::boolean(&left.body, &tool.body, BoolOp::Cut)?
                    .ok_or_else(|| DocError::Invalid(format!("coping to {} leaves nothing of `{name}`", c.name)))?;
                left = Traced::step(cut, &[&left, &tool]);
            }
            let pieces = left.body.lumps()?;
            (left, pieces)
        }
    };
    if pieces.len() < 2 {
        return Err(across());
    }
    for piece in pieces {
        if piece.classify_point(keep)? == kernel::PointClass::Inside {
            if piece.classify_point(past)? != kernel::PointClass::Outside {
                return Err(across());
            }
            let kept = Traced::step(piece, &[&cut]);
            if kept.lineage.is_none() {
                return Err(DocError::Invalid("the coped member's face identities could not be preserved".into()));
            }
            return Ok(kept);
        }
    }
    Err(DocError::Invalid(format!("coping to {} leaves nothing of `{name}` near its other end", c.name)))
}

/// `member` split by the flat-faced sheet `target` moved back along `out` far enough that a face the
/// member is cut by stands `gap` off it: `gap / |cos a|`, `a` between `out` and the face's normal. None
/// unless every face the piece holding `keep` is cut by gets exactly the gap that way.
fn split_moved_back(member: &Body, target: &Body, out: Vec3, keep: Vec3, gap: f64) -> Option<Vec<Body>> {
    let planes = (0..target.face_count()).map(|f| target.planar_face(f)).collect::<Option<Vec<_>>>()?;
    let cosine = |n: Vec3| kernel::direction_cosine(n.into(), out.into()).map_or(0.0, f64::abs);
    let mut cosines: Vec<f64> = planes.iter().map(|p| cosine(p.normal())).filter(|c| *c > 0.1).collect();
    cosines.sort_by(|a, b| b.total_cmp(a));
    cosines.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    cosines.into_iter().find_map(|cos| {
        let back = out * (-gap / cos);
        let moved = kernel::transform(target, back, Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), 0.0).ok()?;
        let pieces = kernel::split_body_by_sheet_where_it_cuts(member, &moved, 0).ok()??;
        let kept = pieces.iter().find(|p| p.classify_point(keep).is_ok_and(|c| c == kernel::PointClass::Inside))?;
        let mut cut = false;
        for face in (0..kept.face_count()).filter_map(|f| kept.planar_face(f)) {
            for p in &planes {
                let n = p.normal();
                if cad_geom::affine::directions_parallel(face.normal().into(), n.into(), 1e-6)
                    && kernel::affine::distance_along((p.origin + back).into(), n.into(), face.origin.into()).abs() < 1e-4
                {
                    if (gap / cos * cosine(n) - gap).abs() > 1e-4 {
                        return None;
                    }
                    cut = true;
                }
            }
        }
        cut.then_some(pieces)
    })
}

/// A plane a member is trimmed to, where it is now: a body face's plane follows the face, as a
/// sketch on that face does.
fn target_plane(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    f: &Feature,
    st: &ModelState,
    plane: &crate::PlaneRef,
    warning: &mut Option<String>,
) -> Result<Plane> {
    let Some(anchor) = crate::face_anchor::plane_face_anchor(plane) else { return doc.resolve_plane_in(vals, plane, 0, f.component, Some(st)) };
    let fst = if crate::eval::plane_outer_reads_geometry(plane) {
        crate::state_in_face_anchor_frame(doc, st, anchor, f.component)?
    } else {
        crate::anchor_frame::state_for_face_anchor_only(doc, st, anchor, f.component)?
    };
    let (pl, note) = doc.resolve_attached_plane_noted(vals, plane, f.component, st, &fst)?;
    if let Some(note) = note {
        crate::eval::append_warning(warning, note);
    }
    Ok(pl)
}

/// Find a member in the model: its record, and its feature laid out (into `layouts`). It must be
/// a member of an earlier feature of the same component, with its body as that feature (or an
/// earlier trim) left it. Changed targets also need refusal: their line and profile no longer
/// establish where their sides are. A planar face target can follow such a body instead.
fn find(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    f: &Feature,
    st: &ModelState,
    layouts: &mut BTreeMap<u64, Layout>,
    r: &TrimMemberRef,
) -> Result<Found> {
    // Named as the design knows it (#28953): a deleted member feature by the name it had.
    let label = doc.feature_label(r.feature.0);
    let mf = doc.feature(r.feature.0).ok_or_else(|| DocError::Unknown(format!("feature `{label}`")))?;
    if !matches!(mf.kind, FeatureKind::FrameMember { .. }) {
        return Err(DocError::Invalid(format!("`{label}` is not a frame member feature")));
    }
    if mf.component != f.component {
        return Err(DocError::Invalid(format!("not supported yet: trimming members of another component (`{label}`)")));
    }
    let record = st
        .frame_members
        .iter()
        .position(|m| m.feature == mf.id && m.line == r.line)
        .ok_or_else(|| DocError::Unknown(format!("member on line `{}` of `{label}` (it must come earlier in the timeline)", r.line)))?;
    let rec = st.frame_members.get(record).ok_or_else(|| DocError::Invalid("member record".into()))?;
    {
        // A later feature may have removed the member's body and given its name to another.
        let body = st
            .body(&rec.body)
            .filter(|b| b.feature == rec.feature)
            .ok_or_else(|| DocError::Unknown(format!("body `{}` (member on line `{}` of `{label}`)", rec.body, r.line)))?;
        if body.component != mf.component || body.transferred || !rec.is_unchanged(&body.body) {
            return Err(DocError::Invalid(format!("`{}` was changed after it was made: trim it before the features that change it", rec.body)));
        }
    }
    if let std::collections::btree_map::Entry::Vacant(slot) = layouts.entry(mf.id) {
        slot.insert(Layout { members: Vec::new() });
    }
    let lay = layouts.get_mut(&mf.id).ok_or_else(|| DocError::Invalid("member layout".into()))?;
    if lay.member(&r.line).is_none() {
        lay.members.push(laid_member(doc, vals, mf, st, &r.line)?);
    }
    Ok(Found { record, feature: mf.id, name: rec.body.clone() })
}
