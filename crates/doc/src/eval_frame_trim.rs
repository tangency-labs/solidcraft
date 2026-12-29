//! General Trim/Extend on frame members. The parent owns all ordinary frame layout, including
//! pairs, auto corners, crossings, fitting and coping. A trim rebuilds an unjointed member from its
//! stock between its two end planes. A jointed member (a corner type, Fit Ends or Coped) is cut
//! where it is instead, so its other end keeps its corner cut, cope or fit ([`recut`]).

use super::*;
use crate::frame::{FittedEnd, MemberRecord, Side, TrimEnd, TrimMemberRef, TrimTarget};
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
    MemberRecord {
        feature,
        line: line.to_string(),
        body: body.to_string(),
        ends,
        fitted: [None, None],
        joint_stock: None,
        built: Some(built.clone()),
    }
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

impl Found {
    fn laid<'a>(&self, st: &ModelState, layouts: &'a BTreeMap<u64, Layout>) -> Result<&'a Laid> {
        st.frame_members
            .get(self.record)
            .and_then(|r| layouts.get(&self.feature)?.member(&r.line))
            .ok_or_else(|| DocError::Invalid("member layout".into()))
    }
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
    /// A whole, unchanged frame body can supply a planar corner face.
    member: Option<Found>,
    /// What the target is called in refusals.
    name: String,
}

/// A corner stop is finite. Its two sides can meet inside the stock even
/// when the stock's middle line misses one or both target axes.
struct CornerStop {
    which: usize,
    /// The stock end before the cut, or the final plane for a flat stop.
    end: Plane,
    targets: Vec<usize>,
    cut: CornerCut,
}

enum CornerCut {
    Pending,
    Flat,
    /// The picked end already includes the gap. Material can only move it back.
    Bounded {
        target: usize,
    },
    Planes {
        faces: Vec<(usize, Plane)>,
        ridge: bool,
        check: SeatCheck,
    },
    Cylinder(crate::frame_cope::Cylinder),
}

enum SeatCheck {
    /// The offset seam itself determines which mitre planes made the cut.
    Mitre,
    /// Tangents can miss a curved surface at a finite end.
    Contact,
    /// A square stop on the first material can seat a post at a spatial joint or open section.
    Material,
}

impl Tool {
    fn bounds_seat(&self) -> bool {
        matches!(self, Self::Plane(_) | Self::Member { side: Some(_), .. } | Self::Line(..) | Self::Point(_))
    }

    /// Explicit sides and surfaces name an extended plane or surface, so
    /// only whole solids participate in a corner.
    fn solid<'a>(&'a self, st: &'a ModelState) -> Option<(&'a str, &'a Body)> {
        match self {
            Self::Member { at, side: None } => Some((&at.name, &st.body(&at.name)?.body)),
            Self::Cope(c) if c.face.is_none() && !c.body.is_surface() => Some((&c.source, &c.body)),
            _ => None,
        }
    }
}

/// Pairs whose exact boxes overlap, in body name order for repeatable cuts.
fn corner_candidates(tools: &[Tool], st: &ModelState) -> Vec<[usize; 2]> {
    let mut solids: Vec<_> = tools.iter().enumerate().filter_map(|(k, t)| t.solid(st).map(|(n, b)| (n, k, b))).collect();
    if solids.len() < 2 {
        return Vec::new();
    }
    solids.sort_by_key(|s| s.0);
    let bodies: Vec<_> = solids.iter().map(|s| s.2.clone()).collect();
    kernel::overlapping_piece_pairs(&bodies)
        .into_iter()
        .filter_map(|[a, b]| {
            let (a, b) = (solids.get(a)?, solids.get(b)?);
            (a.0 != b.0).then_some([a.1, b.1])
        })
        .collect()
}

/// Reject a target whose exact box misses either strip of the extended section.
/// The extrusion is unbounded along the member, even when the post is short.
fn may_cross(laid: &Laid, body: &Body, gap: f64) -> Result<bool> {
    let m = &laid.member;
    for (axis, lo, hi) in [(m.frame.x, m.lo.x, m.hi.x), (m.frame.y, m.lo.y, m.hi.y)] {
        let Some(plane) = Plane::from_normal(m.frame.origin, axis) else { continue };
        let [low, high] = kernel::box_levels(body, &plane)?;
        if high < lo - gap - body.tolerance() || low > hi + gap + body.tolerance() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// For a straight butt, pick the outer side facing the retained stock. End
/// faces (especially the mitre itself) and the inside of a tube aren't sides.
/// A pipe uses its profile tangent instead.
fn facing_side(body: &Body, along: Vec3, keep: Vec3) -> Result<Option<Plane>> {
    let mut best = None;
    let mut alignment = 1e-6;
    for face in (0..body.face_count()).filter_map(|i| body.planar_face(i)) {
        let n = face.normal();
        let Some(cos) = kernel::direction_cosine(n.into(), keep.into()) else { continue };
        if cos < alignment || kernel::direction_cosine(n.into(), along.into()).is_none_or(|c| c.abs() > 1e-9) {
            continue;
        }
        if !kernel::reaches_past_plane(body, &face, body.tolerance())? {
            best = Some(face);
            alignment = cos;
        }
    }
    Ok(best)
}

fn same_face(a: &Plane, b: &Plane) -> bool {
    a.matches_oriented_face(b.origin, b.normal(), 1.0 - 1e-12, 1e-6)
}

/// A pipe has a tangent in each of the four profile directions used
/// by an ordinary butt. Choose the one facing the retained stock.
fn tangent(rail: &Body, laid: &Laid, keep: Vec3) -> Result<Plane> {
    let (x, y) = (laid.plane.x, laid.plane.y);
    let alignment = |n: &Vec3| kernel::direction_cosine((*n).into(), keep.into()).unwrap_or_default();
    let side = [x, -x, y, -y].into_iter().max_by(|a, b| alignment(a).total_cmp(&alignment(b)));
    let p = side.and_then(|n| Plane::from_normal(laid.plane.origin, n)).ok_or_else(no_seat)?;
    Ok(p.offset(kernel::levels_along(rail, &p)?[1]))
}

fn no_seat() -> DocError {
    DocError::Invalid("these targets cannot support the whole end together. Pick one member or a cutting plane".into())
}

fn pipe_radius(laid: &Laid) -> Option<f64> {
    match laid.region.outer.segs.as_slice() {
        [Seg2::Arc { radius, .. }] => Some(*radius),
        _ => None,
    }
}

impl CornerStop {
    /// A ridge lies behind every facing plane, so only stock behind all
    /// of them is removed. In a valley the stock stays in front of each.
    fn straighten(&mut self, stock: &Laid, post: &Body, tools: &[Tool], st: &ModelState, layouts: &BTreeMap<u64, Layout>, gap: f64) -> Result<()> {
        if !matches!(self.cut, CornerCut::Pending) {
            return Ok(());
        }
        let keep = -self.end.normal();
        let mut faces = Vec::new();
        let mut rails = Vec::new();
        let mut section = None;
        let mut spatial = false;
        let mut curved = false;
        let mut whole = false;
        let mut names = BTreeSet::new();
        let mut open = frame_multi_trim::is_open(std::slice::from_ref(&stock.region));
        let mut mitred = true;
        let mut preferred = BTreeSet::new();
        for &k in &self.targets {
            let at = match tools.get(k) {
                Some(Tool::Member { at, .. }) => at,
                Some(Tool::Cope(c)) => {
                    whole = true;
                    c.member.as_ref().ok_or_else(no_seat)?
                }
                _ => return Err(no_seat()),
            };
            let rail = &st.body(&at.name).ok_or_else(no_seat)?.body;
            let laid = at.laid(st, layouts)?;
            if solidcraft_math::affine::directions_parallel(laid.member.dir.into(), keep.into(), 1e-6) {
                continue;
            }
            let across = Plane::new(stock.plane.origin, keep, laid.member.dir).ok_or_else(no_seat)?;
            let first = section.get_or_insert(across.normal());
            spatial |= !solidcraft_math::affine::directions_parallel((*first).into(), across.normal().into(), 1e-6);
            if matches!(tools.get(k), Some(Tool::Cope(_))) {
                // A body pick cannot extend a side past the edge of the body.
                let [lo, hi] = kernel::levels_along(rail, &across)?;
                let [a, b] = kernel::levels_along(post, &across)?;
                if a < lo - post.tolerance() || b > hi + post.tolerance() {
                    return Err(no_seat());
                }
            }
            names.insert(&at.name);
            open |= frame_multi_trim::is_open(std::slice::from_ref(&laid.region));
            let face = if pipe_radius(laid).is_some() {
                mitred &=
                    st.member_ends(at.feature).iter().any(|e| e.body == at.name && e.ends.iter().any(|end| matches!(end, EndCut::Plane { .. })));
                curved = true;
                let rec = st.frame_members.get(at.record).ok_or_else(no_seat)?;
                let ends = current_ends(st, rec, laid);
                let target = Target::Member { member: &laid.member, ends: &ends, side: None };
                let end = if self.which == 0 { data::End::Start } else { data::End::End };
                let standard = solidcraft_feature_frames::frames_route::trim_member_indexed(&stock.member, &[None; 2], end, &[target], 0.0);
                if let Some((_, cut)) = standard.ok().into_iter().flatten().flatten().next() {
                    preferred.insert(k);
                    Plane::from_normal(cut.origin, -cut.normal).ok_or_else(no_seat)?
                } else {
                    tangent(rail, laid, keep)?
                }
            } else if let Some(face) = facing_side(rail, laid.member.dir, keep)? {
                face
            } else if self.targets.iter().all(|&i| matches!(tools.get(i), Some(Tool::Member { .. }))) {
                // An oval or rounded end of a slot has no planar corner to
                // follow. Leave these rails to the ordinary profile-box butt.
                return Ok(());
            } else {
                return Err(no_seat());
            };
            rails.push(rail);
            faces.push((k, face));
        }
        let &(_, first) = faces.first().ok_or_else(no_seat)?;
        self.targets = faces.iter().map(|(k, _)| *k).collect();
        if whole && (curved || spatial || names.len() != 2) {
            return Err(no_seat());
        }
        if faces.iter().all(|(_, face)| same_face(&first, face)) {
            if whole {
                return Err(no_seat());
            }
            self.single_plane(first, gap, open || (curved && names.len() == 1));
            return Ok(());
        }
        // Level rails of different sizes still have one nearest plane.
        // For competing slopes require a pair in one section or a
        // mitred pair under a post leaning sideways.
        if curved
            && (names.len() != 2 || (spatial && !mitred))
            && !faces.iter().all(|(_, face)| solidcraft_math::affine::directions_parallel(first.normal().into(), face.normal().into(), 1e-9))
        {
            return Err(no_seat());
        }
        // A ridge needs a shared crest. A leg ending below a beam can
        // lie behind its top plane without ever reaching that crest.
        let mut supporting = Vec::new();
        for &(k, face) in &faces {
            let mut shared = true;
            let mut bounds = true;
            for rail in &rails {
                let high = kernel::levels_along(rail, &face)?[1];
                if high > rail.tolerance() {
                    bounds = false;
                    break;
                }
                shared &= high >= -rail.tolerance();
            }
            if bounds {
                supporting.push((k, face, shared));
            }
        }
        let ridge = !supporting.is_empty();
        if ridge && (curved || supporting.len() < faces.len() || supporting.iter().any(|p| !p.2)) {
            // A single butt is enough if its plane clears every finite rail.
            let alignment = |p: &Plane| kernel::direction_cosine(p.normal().into(), keep.into()).unwrap_or_default();
            if !mitred {
                // Without a mitre choose the squarest supporting butt.
                preferred.clear();
            }
            supporting
                .sort_by(|a, b| preferred.contains(&a.0).cmp(&preferred.contains(&b.0)).then_with(|| alignment(&a.1).total_cmp(&alignment(&b.1))));
            let (_, face, _) = supporting.last().ok_or_else(no_seat)?;
            self.single_plane(*face, gap, open);
            return Ok(());
        }
        for (_, face) in &mut faces {
            *face = face.offset(gap).flipped(false);
        }
        let check = if curved {
            SeatCheck::Contact
        } else if spatial {
            SeatCheck::Material
        } else {
            SeatCheck::Mitre
        };
        self.cut = CornerCut::Planes { faces, ridge, check };
        Ok(())
    }

    fn single_plane(&mut self, face: Plane, gap: f64, check_material: bool) {
        let plane = face.offset(gap).flipped(false);
        if check_material {
            // An angle or channel may only reach a lower flange. Keep
            // stock behind the plane until the actual walls are checked.
            let faces = self.targets.iter().map(|&k| (k, plane)).collect();
            self.cut = CornerCut::Planes { faces, ridge: false, check: SeatCheck::Material };
        } else {
            self.end = plane;
            self.cut = CornerCut::Flat;
        }
    }

    /// A common supporting plane can pass above a finite rail's end.
    /// Only the rails the cut actually reaches contribute to the trim.
    fn contacts(&self, post: &Body, tools: &[Tool], st: &ModelState, gap: f64) -> Result<(Vec<usize>, f64)> {
        let mut used = Vec::new();
        let mut shortfall = 0.0_f64;
        let tolerance = if let CornerCut::Bounded { target } = &self.cut {
            // The ordinary cut plane already includes the requested gap.
            // Resolve a competing wall to sub-micron precision. The larger
            // sewing tolerance can count both stops even when one misses.
            let tol = post.tolerance().min(1e-7);
            let past = kernel::levels_along(post, &self.end)?[1];
            if past > tol {
                shortfall = past;
            } else if past >= -tol {
                used.push(*target);
            }
            tol
        } else {
            f64::INFINITY
        };
        for &k in &self.targets {
            let (_, rail) = tools.get(k).and_then(|t| t.solid(st)).ok_or_else(no_seat)?;
            if gap == 0.0 {
                if crate::eval::bodies_touch(post, rail)? {
                    used.push(k);
                }
            } else {
                let tol = post.tolerance().max(rail.tolerance()).min(tolerance);
                let faces = |b: &Body| (0..b.face_count()).collect::<Vec<_>>();
                let d = kernel::faces_closest(post, &faces(post), rail, &faces(rail))?.filter(|d| d.exact).ok_or_else(no_seat)?;
                if d.distance < gap - tol {
                    shortfall = shortfall.max(gap - d.distance);
                } else if d.distance <= gap + tol {
                    used.push(k);
                }
            }
        }
        Ok((used, shortfall))
    }

    /// Stop parallel to the stock end at the first material under the walls of the post.
    /// The hollow centre of a tube cannot provide a seat.
    fn seat(&self, stock: &Traced, tools: &[Tool], st: &ModelState, gap: f64, name: &str) -> Result<(Traced, Plane, Vec<usize>)> {
        let bounded = matches!(self.cut, CornerCut::Bounded { .. });
        let mut high = if bounded { 0.0 } else { f64::INFINITY };
        for &k in &self.targets {
            let Some((_, rail)) = tools.get(k).and_then(|t| t.solid(st)) else { continue };
            if let Some(hit) = kernel::boolean(&stock.body, rail, BoolOp::Intersect).map_err(|_| no_seat())? {
                // At a sloping pick, moving the plane by the full gap can
                // overshoot. Measure the shortfall at first contact instead.
                let first = kernel::levels_along(&hit, &self.end)?[0];
                high = high.min(if bounded { first } else { first - gap });
            }
        }
        if !high.is_finite() {
            return Err(DocError::Invalid(format!("`{name}` meets none of the targets")));
        }
        // On a nearly parallel flange the shortfall can stay constant
        // over the full depth of the section. Removing more stock can
        // only increase clearance. Bracket the requested gap between the
        // first hit and the retained end, then bisect that interval.
        let mut low = kernel::levels_along(&stock.body, &self.end)?[0];
        let mut level = high;
        for step in 0..64 {
            let seat = self.end.offset(level);
            let part = if level == 0.0 { stock.clone() } else { cut_planes(stock.clone(), &[seat], false, name)? };
            let (touching, missing) = self.contacts(&part.body, tools, st, gap)?;
            if missing > 0.0 {
                high = level;
                // The measured shortfall is a safe first step and often
                // gives the exact gap without searching.
                if step < 8 {
                    level -= missing;
                    continue;
                }
            } else if !touching.is_empty() {
                return Ok((part, seat, touching));
            } else if level == high {
                return Err(no_seat());
            } else {
                low = level;
            }
            level = low.midpoint(high);
        }
        Err(no_seat())
    }
}

/// Use the kernel's common half-space region as a cutter for a ridge
/// and as the kept region for a valley. The offset faces meet directly,
/// without growing a rail's mitred end into the next rail.
fn cut_planes(member: Traced, faces: &[Plane], ridge: bool, name: &str) -> Result<Traced> {
    let mut sides = Vec::new();
    for face in faces {
        let side = if ridge { face.flipped(false) } else { *face };
        if !sides.iter().any(|p| same_face(p, &side)) {
            sides.push(side);
        }
    }
    let (inside, region) = kernel::behind_planes(&member.body, &sides)?;
    let gone = || DocError::Invalid(format!("trimming leaves nothing of `{name}`"));
    let Some(region) = region else {
        return if inside.is_some() != ridge { Ok(member) } else { Err(gone()) };
    };
    let part = if ridge { kernel::boolean(&member.body, &region, BoolOp::Cut)? } else { inside };
    let cut = Traced::step(part.ok_or_else(gone)?, &[&member, &crate::lineage::numbered_tool(region)]);
    if cut.lineage.is_none() {
        return Err(DocError::Invalid("the trimmed member's face identities could not be preserved".into()));
    }
    if cut.body.lumps()?.len() != 1 {
        return Err(no_seat());
    }
    Ok(cut)
}

/// Axial spans of two collinear lengths meeting end to end. The
/// smaller rim can lie in the larger bore without touching its walls.
fn split_spans(a: &Laid, left: &Body, b: &Laid, right: &Body) -> Result<Option<[[f64; 2]; 2]>> {
    let axis = a.member.dir;
    let tol = left.tolerance().max(right.tolerance());
    if solidcraft_math::affine::lines_angle_deg(axis.into(), b.member.dir.into()).is_none_or(|angle| angle > 1e-7)
        || solidcraft_geom::measure::distance_to_line(a.axis(&[None; 2])?.centre.into(), axis.into(), b.axis(&[None; 2])?.centre.into()) > tol
    {
        return Ok(None);
    }
    let first = kernel::levels_along(left, &a.plane)?;
    let second = kernel::levels_along(right, &a.plane)?;
    let meets = (first[1] - second[0]).abs() <= tol || (second[1] - first[0]).abs() <= tol;
    Ok(meets.then_some([first, second]))
}

/// Two square-ended lengths of the same pipe have one continuous outside
/// surface. No target/stock intersections are needed to locate this joint.
fn split_pipe(
    laid: &Laid,
    current: &[Option<Plane>; 2],
    end: data::End,
    gap: f64,
    pair: [(usize, &Laid, &Body); 2],
    post: &Body,
) -> Result<Option<CornerStop>> {
    let [(i, a, left), (j, b, right)] = pair;
    let Some(radius) = pipe_radius(a) else { return Ok(None) };
    let axis = a.member.dir;
    let tol = left.tolerance().max(right.tolerance());
    if pipe_radius(b) != Some(radius) || kernel::direction_cosine(axis.into(), laid.member.dir.into()).is_none_or(|c| c.abs() > 1e-9) {
        return Ok(None);
    }
    let Some([[lo, hi], [start, finish]]) = split_spans(a, left, b, right)? else { return Ok(None) };
    let [p, q] = kernel::levels_along(post, &a.plane)?;
    let (from, to) = (lo.min(start), hi.max(finish));
    if p <= from + tol || q >= to - tol || p >= lo.max(start) - tol || q <= hi.min(finish) + tol {
        return Ok(None);
    }
    let across = Plane::new(a.axis(&[None; 2])?.centre, laid.member.dir, axis).ok_or_else(no_seat)?;
    let [low, high] = kernel::levels_along(post, &across)?;
    // A wall reaching only the flank needs a material check, just as
    // on an unsplit pipe. Its tangent is not a contact.
    if low > tol || high < -tol {
        return Ok(None);
    }
    let centre = Plane::from_normal(across.origin, laid.member.dir).ok_or_else(no_seat)?;
    let hits = solidcraft_feature_frames::frames_route::trim_member_indexed(&laid.member, current, end, &[Target::Plane(&centre)], 0.0)
        .map_err(|_| no_seat())?;
    let (which, cut) = hits.into_iter().enumerate().find_map(|(k, hit)| hit.map(|(_, c)| (k, c))).ok_or_else(no_seat)?;
    let stock = Plane::from_normal(cut.origin, cut.normal).ok_or_else(no_seat)?;
    let targets = vec![i, j];
    // A splice under just the rounded return of a tube ends short of
    // its straight side walls. Keep the ordinary tangent butt there.
    let seam = a.plane.offset(lo.max(start));
    let mut straight = false;
    let crosses = laid.region.outer.segs.iter().any(|seg| {
        let Seg2::Line { a, b } = seg else { return false };
        straight = true;
        let [u, v] = [a, b].map(|p| seam.height(laid.plane.to_world(*p)));
        u.min(v) < -tol && u.max(v) > tol
    });
    if low <= -radius + tol || high >= radius - tol || (straight && !crosses) {
        return Ok(Some(CornerStop { which, end: stock.offset(-radius - gap), targets, cut: CornerCut::Flat }));
    }
    // Only inside the silhouette, stop stock at the axis and cut once.
    // No material can survive around a rim or past the far side.
    let tool = crate::frame_cope::Cylinder {
        origin: Plane::from_normal(across.origin, axis).ok_or_else(no_seat)?.offset(from).origin,
        axis,
        radius: radius + gap,
        length: to - from,
    };
    Ok(Some(CornerStop { which, end: stock, targets, cut: CornerCut::Cylinder(tool) }))
}

fn replay_fit(member: Traced, fit: &FittedEnd, name: &str) -> Result<Traced> {
    match fit {
        FittedEnd::Planes { faces, ridge, .. } => cut_planes(member, faces, *ridge, name),
        FittedEnd::Cylinder { tool, .. } => {
            let cutter = crate::lineage::numbered_tool(kernel::cylinder(tool.origin, tool.axis, tool.radius, tool.length)?);
            let part = kernel::boolean(&member.body, &cutter.body, BoolOp::Cut).map_err(|_| no_seat())?.ok_or_else(no_seat)?;
            let cut = Traced::step(part, &[&member, &cutter]);
            if cut.lineage.is_none() || cut.body.lumps()?.len() != 1 {
                return Err(no_seat());
            }
            Ok(cut)
        }
    }
}

/// Clip each target to the extended section before choosing the nearer end:
/// the centre of a long sloping rail can be nearer the other end.
fn corner_stops(
    laid: &Laid,
    current: &[Option<Plane>; 2],
    (end, gap, continuous_pipe_seat): (data::End, f64, bool),
    tools: &[Tool],
    pairs: &[[usize; 2]],
    (st, layouts): (&ModelState, &BTreeMap<u64, Layout>),
    name: &str,
) -> Result<Vec<CornerStop>> {
    if tools.len() < 2 {
        return Ok(Vec::new());
    }
    let mut candidates = BTreeMap::new();
    for k in 0..tools.len() {
        let Some((source, body)) = tools.get(k).and_then(|t| t.solid(st)) else { continue };
        if source == name {
            return Err(DocError::Invalid(format!("`{name}` can't be trimmed to itself")));
        }
        if may_cross(laid, body, gap)? {
            candidates.insert(k, (source, body));
        }
    }
    let mut stops = Vec::new();
    let mut continuous = BTreeSet::new();
    // A branch sharing either piece must be considered with both.
    let local: Vec<_> = pairs.iter().filter(|pair| pair.iter().all(|k| candidates.contains_key(k))).collect();
    let mut neighbours = BTreeMap::<usize, BTreeSet<usize>>::new();
    for &&[i, j] in &local {
        neighbours.entry(i).or_default().insert(j);
        neighbours.entry(j).or_default().insert(i);
    }
    for &&[i, j] in &local {
        let rail = |k| -> Option<_> {
            let Tool::Member { at, .. } = tools.get(k)? else { return None };
            Some((at, at.laid(st, layouts).ok()?, st.body(&at.name)?))
        };
        let (Some((one, a, left)), Some((two, b, right))) = (rail(i), rail(j)) else { continue };
        let (Some(of_i), Some(of_j)) = (neighbours.get(&i), neighbours.get(&j)) else { continue };
        let pipes = of_i.len() == 1 && of_j.len() == 1 && left.round_member().is_ok() && right.round_member().is_ok();
        if pipes && continuous_pipe_seat {
            let post = st.body(name).ok_or_else(no_seat)?;
            if let Some(stop) = split_pipe(laid, current, end, gap, [(i, a, &left.body), (j, b, &right.body)], &post.body)? {
                stops.push(stop);
                continuous.extend([i, j]);
                continue;
            }
        }
        // An oblique brace can share one butt across a split chord.
        // Prove the plane clears both lengths before intersecting the
        // brace with either rim (coincident walls can leave open loops).
        let saved_butt = pipes && !continuous_pipe_seat && pipe_radius(a).is_some_and(|r| pipe_radius(b) == Some(r));
        let oblique = kernel::direction_cosine(a.member.dir.into(), laid.member.dir.into()).is_some_and(|c| c.abs() > 1e-9);
        if !(saved_butt || oblique) || split_spans(a, &left.body, b, &right.body)?.is_none() {
            continue;
        }
        let ends = |at: &Found, m: &Laid| st.frame_members.get(at.record).map(|r| current_ends(st, r, m)).ok_or_else(no_seat);
        let targets = [
            Target::Member { member: &a.member, ends: &ends(one, a)?, side: None },
            Target::Member { member: &b.member, ends: &ends(two, b)?, side: None },
        ];
        let Ok(hits) = solidcraft_feature_frames::frames_route::trim_member_indexed(&laid.member, current, end, &targets, gap) else { continue };
        if saved_butt {
            // The original centre-line trim succeeded. Leave these two picks
            // to that same ordinary cut, including its cap name and gap.
            continuous.extend([i, j]);
            continue;
        }
        let (which, cut) = match hits {
            [Some((_, cut)), None] => (0, cut),
            [None, Some((_, cut))] => (1, cut),
            _ => continue,
        };
        let plane = Plane::from_normal(cut.origin, cut.normal).ok_or_else(no_seat)?;
        let stop = CornerStop { which, end: plane, targets: vec![i, j], cut: CornerCut::Flat };
        // A step or branch can project above the plane but miss the
        // finite brace altogether. Check the retained solid in that case.
        let mut check: BTreeSet<_> = of_i.union(of_j).copied().filter(|&k| k != i && k != j).collect();
        let mut stepped = false;
        for (k, rail) in [(i, &left.body), (j, &right.body)] {
            let low = kernel::levels_along(rail, &plane)?[0];
            if low < gap - rail.tolerance() {
                check.insert(k);
            }
            stepped |= (low - gap).abs() > rail.tolerance();
        }
        // Open flanges can miss the brace at the profile-box plane.
        let open = |m: &Laid| pipe_radius(m).is_none() && frame_multi_trim::is_open(std::slice::from_ref(&m.region));
        if stepped || !check.is_empty() || open(a) || open(b) {
            let mut ends = *current;
            *ends.get_mut(which).ok_or_else(no_seat)? = Some(plane);
            let Ok(brace) = build(laid, &ends, (0, true)) else { continue };
            let clear = check.iter().all(|k| {
                let Some((_, other)) = candidates.get(k) else { return false };
                let faces = |b: &Body| (0..b.face_count()).collect::<Vec<_>>();
                kernel::faces_closest(&brace.body, &faces(&brace.body), other, &faces(other))
                    .is_ok_and(|d| d.is_some_and(|d| d.exact && d.distance > gap + other.tolerance()))
                    && matches!(kernel::boolean(&brace.body, other, BoolOp::Intersect), Ok(None))
            });
            let seats = stop.contacts(&brace.body, tools, st, gap).is_ok_and(|(touching, missing)| !touching.is_empty() && missing == 0.0);
            if !clear || !seats {
                continue;
            }
        }
        stops.push(stop);
        continuous.extend([i, j]);
    }
    // Only query contact for pairs still near this section. Use the
    // whole rails here: hollow walls can meet outside the post footprint.
    let mut contacts = Vec::new();
    for &[a, b] in local {
        if continuous.contains(&a) || continuous.contains(&b) {
            continue;
        }
        let (Some((_, left)), Some((_, right))) = (candidates.get(&a), candidates.get(&b)) else { continue };
        if crate::eval::bodies_touch(left, right)? {
            contacts.push([a, b]);
            continue;
        }
        if let (Some(Tool::Member { at: one, .. }), Some(Tool::Member { at: two, .. })) = (tools.get(a), tools.get(b))
            && split_spans(one.laid(st, layouts)?, left, two.laid(st, layouts)?, right)?.is_some()
        {
            contacts.push([a, b]);
        }
    }
    // Separate parallel rails can catch opposite walls of the post.
    // Include a lone length alongside a split rail on the same terms
    // as a split one. Only their intersections with this section count.
    let mut individual = BTreeSet::new();
    let mut nearby = Vec::new();
    for &k in candidates.keys() {
        let Some(Tool::Member { at, side: None }) = tools.get(k) else { continue };
        let rail = at.laid(st, layouts)?;
        if continuous.contains(&k) || kernel::direction_cosine(rail.member.dir.into(), laid.member.dir.into()).is_none_or(|c| c.abs() > 1e-9) {
            continue;
        }
        let axis = rail.member.dir;
        let centre = rail.axis(&[None; 2])?.centre;
        let across = Plane::new(centre, axis, laid.member.dir).ok_or_else(no_seat)?;
        if pipe_radius(rail).is_some() {
            // A post offset to one side can miss a pipe's tangent.
            // Seat it on the first material under its nearest wall.
            let post = st.body(name).ok_or_else(no_seat)?;
            let [lo, hi] = kernel::levels_along(&post.body, &across)?;
            if lo > post.body.tolerance() || hi < -post.body.tolerance() {
                individual.insert(k);
            }
            continue;
        }
        for &(j, other, point) in &nearby {
            if solidcraft_math::affine::directions_parallel(axis.into(), other, 1e-9) && across.height(point).abs() > 1e-6 {
                individual.extend([k, j]);
            }
        }
        nearby.push((k, axis.into(), centre));
    }
    let mut hits = BTreeMap::new();
    for k in contacts.iter().flatten().copied().chain(individual.iter().copied()).collect::<BTreeSet<_>>() {
        let Some(&(source, body)) = candidates.get(&k) else { continue };
        let [from, to] = kernel::box_levels(body, &laid.plane)?;
        let stock = frame_multi_trim::coped_tool(&laid.plane, std::slice::from_ref(&laid.region), from, to, &[], 0.0)?;
        let part = kernel::boolean(&stock.body, body, BoolOp::Intersect).map_err(|_| no_seat())?;
        let (lo, hi) = if let Some(part) = &part {
            let b = part.exact_bounds()?;
            (b.min, b.max)
        } else if gap > 0.0 {
            // Only a mitre shares an offset seam. An unmitred rail
            // outside the section must not displace the butt that reaches it.
            let Some(Tool::Member { at, .. }) = tools.get(k) else { continue };
            if !st.member_ends(at.feature).iter().any(|e| e.body == at.name && e.ends.iter().any(|end| matches!(end, EndCut::Plane { .. }))) {
                continue;
            }
            // Locate the bare mitre by its nearest point.
            let faces = |b: &Body| (0..b.face_count()).collect::<Vec<_>>();
            let Some(d) = kernel::faces_closest(&stock.body, &faces(&stock.body), body, &faces(body))? else { continue };
            if !d.exact || d.distance > gap {
                continue;
            }
            (d.to, d.to)
        } else {
            continue;
        };
        let run = solidcraft_feature_frames::frames_route::member_run_on(&laid.member, current, end, lo, hi, laid.region.interior_point())
            .map_err(|why| refused(&laid.id, why))?;
        hits.insert(k, (source, part, run));
    }
    // A pipe against the side of a sloping rail is a clearance constraint.
    // Keep the rail's ordinary butt separate, just as for a picked face,
    // so shared_seat checks the finite pipes before moving the cut back.
    let sloping_seat = |targets: &[usize], which: usize| -> Option<usize> {
        if targets.len() < 2 {
            return None;
        }
        let mut seat = None;
        for &k in targets {
            let Tool::Member { at, side: None } = tools.get(k)? else { return None };
            let rail = at.laid(st, layouts).ok()?;
            if pipe_radius(rail).is_some() {
                if kernel::direction_cosine(rail.member.dir.into(), laid.member.dir.into())?.abs() > 1e-9 {
                    return None;
                }
            } else if seat.replace((k, at, rail)).is_some() {
                return None;
            }
        }
        let (k, at, rail) = seat?;
        let ends = current_ends(st, st.frame_members.get(at.record)?, rail);
        let target = Target::Member { member: &rail.member, ends: &ends, side: None };
        let cuts = solidcraft_feature_frames::frames_route::trim_member_indexed(&laid.member, current, end, &[target], gap).ok()?;
        let (_, cut) = cuts.get(which).copied().flatten()?;
        if solidcraft_math::affine::directions_parallel(cut.normal.into(), laid.member.dir.into(), 1e-7) {
            return None;
        }
        // The profile box alone cannot supply a planar seat on a rounded section.
        let face = facing_side(&st.body(&at.name)?.body, rail.member.dir, -cut.normal).ok()??;
        face.offset(gap).matches_oriented_face(cut.origin, -cut.normal, 1.0 - 1e-12, 1e-6).then_some(k)
    };
    for which in [0, 1] {
        let mut neighbours: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for &[a, b] in &contacts {
            if [a, b].iter().all(|k| hits.get(k).is_some_and(|(_, _, run)| run.which == which))
                && [a, b].iter().any(|k| hits.get(k).is_some_and(|(_, part, _)| part.is_some()))
            {
                neighbours.entry(a).or_default().push(b);
                neighbours.entry(b).or_default().push(a);
            }
        }
        for &k in &individual {
            if hits.get(&k).is_some_and(|(_, part, run)| part.is_some() && run.which == which) {
                neighbours.entry(k).or_default();
            }
        }
        let plane = if which == 0 { laid.plane.flipped(false) } else { laid.plane };
        while let Some(&first) = neighbours.keys().next() {
            let mut far = f64::NEG_INFINITY;
            let mut targets = Vec::new();
            let mut pending = vec![first];
            while let Some(k) = pending.pop() {
                let Some(next) = neighbours.remove(&k) else { continue };
                pending.extend(next);
                if let Some((source, part, _)) = hits.get(&k) {
                    if let Some(part) = part {
                        let [_, hi] = kernel::levels_along(part, &plane)?;
                        far = far.max(hi);
                    }
                    targets.push((*source, k));
                }
            }
            targets.sort_unstable();
            let mut targets: Vec<_> = targets.into_iter().map(|(_, k)| k).collect();
            if let Some(seat) = sloping_seat(&targets, which) {
                targets.retain(|&k| k != seat);
            }
            stops.push(CornerStop { which, end: plane.offset(far), targets, cut: CornerCut::Pending });
        }
    }
    Ok(stops)
}

/// The kernel's extent check tests the separation of the two planes
/// at corresponding corners of the section. Flip the farther stop to
/// bound a slice of stock between them. A crossing pair has no such slice.
fn before_stop(laid: &Laid, which: usize, near: Plane, far: Plane) -> bool {
    let bounds = if which == 0 { [Some(far), Some(near.flipped(false))] } else { [Some(near.flipped(false)), Some(far)] };
    solidcraft_feature_frames::frames_route::member_extent(&laid.member, &bounds).is_ok()
}

impl CornerStop {
    fn limits(&self) -> Vec<Plane> {
        match &self.cut {
            CornerCut::Planes { faces, .. } => faces.iter().map(|(_, face)| *face).collect(),
            CornerCut::Cylinder(tool) => vec![self.end, self.end.offset(-tool.radius)],
            _ => vec![self.end],
        }
    }
}

/// An offset pipe's tangent is only an upper bound on its reach.
/// A picked seat sets both the angle and the furthest extent of the cut.
/// Without one, try the nearest square support before searching the rails.
fn shared_seat(
    laid: &Laid,
    which: usize,
    corners: &[CornerStop],
    cut: Option<(usize, Plane)>,
    tools: &[Tool],
    st: &ModelState,
) -> Result<Option<CornerStop>> {
    let axis = if which == 0 { laid.plane.flipped(false) } else { laid.plane };
    let square = |plane: &Plane| solidcraft_math::affine::directions_parallel(axis.normal().into(), plane.normal().into(), 1e-7);
    let mut targets = Vec::new();
    let mut planes = Vec::new();
    let mut bound = None;
    if let Some((k, plane)) = cut {
        match tools.get(k) {
            // A whole rail can supply a sloping butt just like a named
            // side. Only a square butt can join the level supports.
            Some(Tool::Member { side: None, .. }) if square(&plane) => {
                targets.push(k);
                planes.push(plane);
            }
            Some(Tool::Cope(_)) | None => return Ok(None),
            Some(_) => bound = Some((k, plane)),
        }
    }
    // A sloping seat can cross a level support plane outside the
    // actual tube. Only material under the post can move the cut back.
    let mut needs_material = bound.is_some_and(|(_, end)| !square(&end));
    for stop in corners.iter().filter(|s| s.which == which) {
        let plane = match &stop.cut {
            CornerCut::Flat => stop.end,
            CornerCut::Planes { faces, ridge, .. } => {
                let Some((_, p)) = faces.iter().find(|(_, p)| square(p)) else { return Ok(None) };
                if !ridge && !faces.iter().all(|(_, q)| same_face(p, q)) {
                    return Ok(None);
                }
                needs_material = true;
                *p
            }
            _ => return Ok(None),
        };
        planes.push(plane);
        targets.extend_from_slice(&stop.targets);
    }
    if !needs_material || !planes.iter().all(square) {
        return Ok(None);
    }
    if let Some((target, end)) = bound {
        return Ok(Some(CornerStop { which, end, targets, cut: CornerCut::Bounded { target } }));
    }
    let Some(plane) = planes.into_iter().min_by(|a, b| axis.height(a.origin).total_cmp(&axis.height(b.origin))) else { return Ok(None) };
    let mut far = f64::NEG_INFINITY;
    for &k in &targets {
        let Some(Tool::Member { at, side: None }) = tools.get(k) else { return Ok(None) };
        let rail = st.body(&at.name).ok_or_else(no_seat)?;
        far = far.max(kernel::levels_along(&rail.body, &axis)?[1]);
    }
    let faces = targets.iter().map(|&k| (k, plane)).collect();
    let cut = CornerCut::Planes { faces, ridge: false, check: SeatCheck::Material };
    Ok(Some(CornerStop { which, end: axis.offset(far), targets, cut }))
}

/// Resolve each end independently. A deeper target hidden behind an
/// entire cut cannot change that cut, even if the deeper rail is split.
fn resolve_stops(
    laid: &Laid,
    corners: &mut Vec<CornerStop>,
    cuts: &mut [Option<(usize, Plane)>; 2],
    tools: &[Tool],
    st: &ModelState,
    name: &str,
) -> Result<()> {
    for (which, cut) in cuts.iter_mut().enumerate() {
        let mut options = Vec::new();
        if let Some((_, p)) = cut {
            options.push((vec![*p], false));
        }
        for stop in corners.iter().filter(|s| s.which == which) {
            options.push((stop.limits(), matches!(stop.cut, CornerCut::Planes { ridge: true, .. })));
        }
        if options.len() < 2 {
            continue;
        }
        // A ridge is the intersection of its two half-spaces. A stop
        // clearing either one clears the ridge, including a level crest.
        // A valley can rise on either side, so it must clear both.
        let covers = |a: &[Plane], b: &[Plane], ridge: bool| {
            a.iter().all(|&p| {
                if ridge && a.len() == 1 {
                    b.iter().any(|&q| same_face(&p, &q) || before_stop(laid, which, p, q))
                } else {
                    b.iter().all(|&q| before_stop(laid, which, p, q))
                }
            })
        };
        let winner = options.iter().find(|(a, _)| {
            options.iter().all(|(b, ridge)| std::ptr::eq(a, b) || covers(a, b, *ridge) || matches!((&a[..], &b[..]), ([p], [q]) if same_face(p, q)))
        });
        // Keep a ridge that already clears every other stop. Otherwise
        // resolve competing supports together, including ties.
        if !matches!(winner, Some((_, true)))
            && let Some(seat) = shared_seat(laid, which, corners, *cut, tools, st)?
        {
            *cut = None;
            corners.retain(|s| s.which != which);
            corners.push(seat);
            continue;
        }
        let (winner, _) = winner.ok_or_else(|| DocError::Invalid(format!("a corner and another target both trim the same end of `{name}`")))?;
        if cut.is_some_and(|(_, p)| covers(winner, &[p], false)) {
            *cut = None;
        }
        corners.retain(|s| s.which != which || !covers(winner, &s.limits(), matches!(s.cut, CornerCut::Planes { ridge: true, .. })));
        // Several lengths can share one plane. Test contact across the
        // whole seat, since an offset pipe may miss its own tangent.
        let mut targets = Vec::new();
        corners.retain(|s| {
            if s.which == which && matches!(s.cut, CornerCut::Flat) {
                targets.extend_from_slice(&s.targets);
                false
            } else {
                true
            }
        });
        if !targets.is_empty() {
            let [plane] = winner.as_slice() else { return Err(no_seat()) };
            corners.push(CornerStop { which, end: *plane, targets, cut: CornerCut::Flat });
        }
    }
    Ok(())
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
                    let q = crate::construct::point(ctx, &point.0).map_err(|e| e.reworded(|e| format!("the point to trim to is gone ({e})")))?;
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
                            .map_err(|e| e.reworded(|e| format!("the edge to trim to is not a straight line ({e})")))?;
                    }
                    let (at, along) =
                        crate::construct::line(ctx, &line.0).map_err(|e| e.reworded(|e| format!("the line to trim to is gone ({e})")))?;
                    Ok(Tool::Line(at, along))
                }
                TrimTarget::Surface { surface } => {
                    let ctx = ctx.as_ref().ok_or_else(|| DocError::Invalid("trim reference state".into()))?;
                    let (b, face) =
                        crate::construct::face_pick(ctx.st, &surface.0).map_err(|e| e.reworded(|e| format!("the face to trim to is gone ({e})")))?;
                    Ok(Tool::Cope(Box::new(Cope {
                        body: b.body.clone(),
                        face: Some(face),
                        member: None,
                        source: b.name.clone(),
                        name: format!("the face of `{}`", b.name),
                    })))
                }
                TrimTarget::Body { body } => {
                    let b = st.body(&body.0).ok_or_else(|| DocError::Unknown(format!("body `{}`", body.0)))?;
                    if b.body.is_mesh() {
                        return Err(DocError::Invalid(format!("not supported yet: trimming to the mesh body `{}`", b.name)));
                    }
                    let member = st.frame_members.iter().find(|r| r.body == b.name && r.is_unchanged(&b.body)).and_then(|r| {
                        let id = TrimMemberRef { feature: r.feature.into(), line: r.line.clone() };
                        find(doc, vals, f, st, &mut layouts, &id).ok()
                    });
                    Ok(Tool::Cope(Box::new(Cope { body: b.body.clone(), face: None, source: b.name.clone(), member, name: format!("`{}`", b.name) })))
                }
            })
            .collect::<Result<Vec<_>>>()?
    };
    let pairs = corner_candidates(&tools, st);
    let mut seen = HashSet::new();
    let mut batch = Vec::with_capacity(members.len());
    for r in members {
        if !seen.insert(r) {
            return Err(DocError::Invalid(format!("member `{}` of {} is listed twice", r.line, doc.feature_label(r.feature.0))));
        }
        batch.push(find(doc, vals, f, st, &mut layouts, r)?);
    }
    // Every member sees the same targets. A member cannot trim to
    // itself, so no valid cut depends on another result of this batch.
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
    let trim_one = |m: &Found| -> Result<_> {
        let mut used = BTreeSet::new();
        let rec = st.frame_members.get(m.record).cloned().ok_or_else(|| DocError::Invalid("member record".into()))?;
        let lay = layouts.get(&m.feature).ok_or_else(|| DocError::Invalid("member layout".into()))?;
        let laid = lay.member(&rec.line).ok_or_else(|| DocError::Unknown(format!("line `{}` of {}", rec.line, doc.feature_label(m.feature))))?;
        let current = current_ends(st, &rec, laid);
        // Its own ends are checked before its targets, as they always were.
        laid.axis(&current)?;
        let mut corners = corner_stops(laid, &current, (end_choice(*end), gap, f.continuous_pipe_seat), &tools, &pairs, (st, &layouts), &m.name)?;
        if !corners.is_empty() {
            let post = st.body(&rec.body).ok_or_else(|| DocError::Unknown(format!("body `{}`", rec.body)))?;
            for stop in &mut corners {
                stop.straighten(laid, &post.body, &tools, st, &layouts, gap)?;
            }
            corners.retain(|s| !matches!(s.cut, CornerCut::Pending));
        }
        let grouped: BTreeSet<_> = corners.iter().flat_map(|c| c.targets.iter().copied()).collect();
        // The targets as the trim workflow takes them: a member (its layout and its ends as they
        // are now) or a plane; copes are made after (`index`: each kernel target's tool).
        let mut targets = Vec::with_capacity(tools.len());
        let mut index = Vec::with_capacity(tools.len());
        for (k, tool) in tools.iter().enumerate() {
            if grouped.contains(&k) || matches!(tool, Tool::Cope(_)) {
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
        let hits = if targets.is_empty() {
            [None, None]
        } else {
            let result = solidcraft_feature_frames::frames_route::trim_member_indexed(&laid.member, &current, end_choice(*end), &targets, gap);
            result
                .or_else(|why| match why {
                    TrimRefusal::MeetsNone if !corners.is_empty() || tools.iter().any(|t| matches!(t, Tool::Cope(_))) => Ok([None, None]),
                    _ => Err(why),
                })
                .map_err(|why| match why {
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
                })?
        };
        let mut cuts = [None, None];
        for (slot, hit) in cuts.iter_mut().zip(hits) {
            if let Some((k, cut)) = hit {
                *slot = Some((tool_of(k), Plane::from_normal(cut.origin, cut.normal).ok_or_else(no_seat)?));
            }
        }
        let requested = cuts;
        resolve_stops(laid, &mut corners, &mut cuts, &tools, st, &m.name)?;
        let mut moved = cuts.map(|c| c.is_some());
        let mut ends = current;
        for (e, cut) in ends.iter_mut().zip(cuts) {
            if let Some((k, plane)) = cut {
                used.insert(k);
                *e = Some(plane);
            }
        }
        for stop in &corners {
            *moved.get_mut(stop.which).ok_or_else(no_seat)? = true;
            *ends.get_mut(stop.which).ok_or_else(no_seat)? = Some(stop.end);
        }
        let mut before = ends;
        let mut runs = Vec::new();
        for (k, tool) in tools.iter().enumerate() {
            let Tool::Cope(c) = tool else { continue };
            if grouped.contains(&k) {
                continue;
            }
            used.insert(k);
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
        // Every Frame Member now numbers its faces by section segment, a member saved before #23812 too: the
        // old kernel's order it was saved under can't be rebuilt (`LEGACY_FRAME_FACE_NAMES` in eval.rs).
        let kernel_order = false;
        // A tip plane locates an end, but does not describe its fit.
        // Discard the replaced fits and replay the others on full stock,
        // including when the opposite end is a frame's original mitre.
        let mut fitted = rec.fitted.clone();
        let mut stock_ends = current;
        for (((fit, end), old), moved) in fitted.iter_mut().zip(&mut ends).zip(&mut stock_ends).zip(moved) {
            if let Some(FittedEnd::Planes { stock, .. } | FittedEnd::Cylinder { stock, .. }) = fit {
                *old = Some(*stock);
                if moved {
                    *fit = None;
                } else {
                    *end = *old;
                }
            }
        }
        let plain = doc.feature(rec.feature).is_some_and(|mf| unjointed(&mf.kind, &rec.line));
        let make_stock = |ends: [Option<Plane>; 2]| -> Result<Traced> {
            if plain {
                return build(laid, &ends, (rec.feature, kernel_order));
            }
            let mut stock_ends = stock_ends;
            let live = st.body(&rec.body).ok_or_else(|| DocError::Unknown(format!("body `{}`", rec.body)))?;
            // The fitted body can have a different face order under the same name.
            let mut body = rec.joint_stock.as_deref().map_or_else(|| live.traced(), ModelBody::historical_operand);
            for (k, (moved, end)) in moved.iter().zip(ends).enumerate() {
                if let (true, Some(end)) = (moved, end) {
                    body = recut(laid, &stock_ends, end, k, body, (rec.feature, kernel_order), &m.name)?;
                    if let Some(slot) = stock_ends.get_mut(k) {
                        *slot = Some(end);
                    }
                }
            }
            Ok(body)
        };
        let mut body = make_stock(ends)?;
        let mut stock = (!plain).then(|| body.clone());
        let mut rebuild = false;
        for fit in fitted.iter().flatten() {
            body = replay_fit(body, fit, &m.name)?;
        }
        for stop in &corners {
            let fit = match &stop.cut {
                CornerCut::Pending => return Err(no_seat()),
                CornerCut::Bounded { .. } => {
                    // Stock was built to the pick itself. Test that finite cut,
                    // since the pipe tangent can cross it outside the post.
                    let (seated, plane, touching) = stop.seat(&body, &tools, st, gap, &m.name)?;
                    used.extend(touching);
                    if plane == stop.end {
                        continue;
                    }
                    body = seated;
                    FittedEnd::Planes { stock: stop.end, faces: vec![plane], ridge: false }
                }
                CornerCut::Flat => {
                    let (contacts, _) = stop.contacts(&body.body, &tools, st, gap)?;
                    if contacts.is_empty() && cuts.get(stop.which).is_none_or(Option::is_none) {
                        return Err(no_seat());
                    }
                    used.extend(contacts);
                    continue;
                }
                CornerCut::Cylinder(tool) => {
                    let fit = FittedEnd::Cylinder { stock: stop.end, tool: tool.clone() };
                    body = replay_fit(body, &fit, &m.name)?;
                    used.extend(&stop.targets);
                    fit
                }
                CornerCut::Planes { faces, ridge, check } => {
                    let planes = faces.iter().map(|(_, plane)| *plane).collect::<Vec<_>>();
                    let mut fit = FittedEnd::Planes { stock: stop.end, faces: planes, ridge: *ridge };
                    let mut cut = replay_fit(body.clone(), &fit, &m.name)?;
                    if matches!(check, SeatCheck::Mitre) {
                        // A mitre's offset seam can enter the post even when
                        // the bare rail falls outside the section.
                        for &(k, plane) in faces {
                            if (0..cut.body.face_count()).filter_map(|i| cut.body.planar_face(i)).any(|p| same_face(&p, &plane)) {
                                used.insert(k);
                            }
                        }
                    } else {
                        let (contacts, missing) = stop.contacts(&cut.body, &tools, st, gap)?;
                        if contacts.is_empty() || missing > 0.0 {
                            if matches!(check, SeatCheck::Contact) {
                                return Err(no_seat());
                            }
                            let (seated, plane, touching) = stop.seat(&body, &tools, st, gap, &m.name)?;
                            cut = seated;
                            fit = FittedEnd::Planes { stock: stop.end, faces: vec![plane], ridge: false };
                            used.extend(touching);
                        } else {
                            used.extend(contacts);
                        }
                    }
                    body = cut;
                    fit
                }
            };
            // A single plane replaces the stock cap, including at a
            // slant. Build it with the same role as an ordinary butt.
            if let [plane] = fit.exposed_planes(&body.body).as_slice() {
                *ends.get_mut(stop.which).ok_or_else(no_seat)? = Some(*plane);
                *before.get_mut(stop.which).ok_or_else(no_seat)? = Some(*plane);
                rebuild = true;
                continue;
            }
            if let Some(slot) = fitted.get_mut(stop.which) {
                *slot = Some(fit);
            }
        }
        if rebuild {
            body = make_stock(ends)?;
            stock = (!plain).then(|| body.clone());
            for fit in fitted.iter().flatten() {
                body = replay_fit(body, fit, &m.name)?;
            }
        }
        // Later end selection uses the actual tip, not the run-on stock.
        for (which, (slot, fit)) in before.iter_mut().zip(&fitted).enumerate() {
            if fit.is_some() {
                let outward = if which == 0 { laid.plane.flipped(false) } else { laid.plane };
                *slot = Some(outward.offset(kernel::levels_along(&body.body, &outward)?[1]));
            }
        }
        for (c, run) in &runs {
            body = cope(body, c, offset_by, run.cut.normal, run.keep, run.past, &m.name)?;
        }
        // Competing slopes need not admit a shared square seat. A
        // material cut replacing a tangent must still clear the pick.
        for (original, resolved) in requested.into_iter().zip(cuts) {
            if let (Some((k, plane)), None) = (original, resolved)
                && (tools.get(k).is_some_and(Tool::bounds_seat)
                    || corners.iter().any(|s| matches!(s.cut, CornerCut::Bounded { target } if target == k)))
                && kernel::reaches_past_plane(&body.body, &plane, body.body.tolerance())?
            {
                return Err(no_seat());
            }
        }
        let i = st.bodies.iter().position(|b| b.name == rec.body).ok_or_else(|| DocError::Unknown(format!("body `{}`", rec.body)))?;
        let Some(mb) = st.bodies.get(i) else { return Err(DocError::Unknown(format!("body `{}`", rec.body))) };
        let mut made = record(rec.feature, &rec.line, &rec.body, before, &body.body);
        if fitted.iter().any(Option::is_some) {
            made.joint_stock = stock.map(|stock| std::sync::Arc::new(mb.remade(stock)));
        }
        made.fitted = fitted;
        // Only a free-form cope lacks a replayable cut. A planar joint
        // remains a member even when the rails were picked as bodies.
        if !runs.is_empty() {
            made.built = None;
        }
        // Its faces keep the names the member feature gave them, so what later features picked
        // on it stays picked.
        let mut rebuilt = ModelBody::traced_new(mb.name.clone(), body, mb.feature);
        // Trimming preserves this physical member, which later gusset/plate attachments identify.
        rebuilt.frame_member_line = mb.frame_member_line.clone();
        Ok((i, rebuilt, made, used))
    };
    let trimmed = kernel::map_on_threads(&batch, FIT_THREADS, trim_one);
    let mut used = BTreeSet::new();
    // Apply the replacements and report errors in the original pick order.
    for (m, result) in batch.iter().zip(trimmed) {
        let (i, rebuilt, made, contacts) = result.ok_or_else(|| DocError::Invalid(format!("trimming `{}` failed", m.name)))??;
        used.extend(contacts);
        if let (Some(slot), Some(r)) = (st.bodies.get_mut(i), st.frame_members.get_mut(m.record)) {
            *slot = rebuilt;
            *r = made;
        }
    }
    for (k, tool) in tools.iter().enumerate() {
        if !used.contains(&k) {
            let target = match tool {
                Tool::Member { at, .. } => format!("`{}`", at.name),
                Tool::Cope(c) => c.name.clone(),
                _ => format!("target {}", k + 1),
            };
            crate::eval::append_warning(warning, format!("Trim/Extend did not use {target}: no member end met it"));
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
                if solidcraft_math::affine::directions_parallel(face.normal().into(), n.into(), 1e-6)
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
