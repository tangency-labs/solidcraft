//! Which parts touch each other and have no weld between them (#34917, part of W69): a read-only
//! check over the parts as they are now and the design's welds as they stand. A forgotten weld is
//! easy to miss on a design with many parts, and it is missed all the more when an agent placed
//! the welds (`weld.status` says each weld is built, but names no parts a missing weld would
//! join).
//!
//! The joints come from the joint finder ([`solidcraft_feature_weld::weld_joints::find_joints_among`]),
//! the same result picking uses; this check changes nothing about that (Q79: joint finding is part
//! of picking). A pair counts as welded when the beads of a weld that builds touch both parts: the
//! parts named in the weld's picks are not enough, for a spot weld picked on its top sheet names
//! only that sheet. A pair held only by tack welds is still listed, marked `tacks_only`: tacks
//! hold parts in place for welding, and the finished joint still needs its weld.
//!
//! # Not covered
//!
//! The joints the finder reads today (planar faces, straight edges and flush runs round a bend);
//! a mesh part has no joints and goes to `unchecked`. Whether a weld is long or strong enough is
//! left out. Without `sealed`, a joint line left open on a pair that already has a weld is not
//! listed, because a one-sided fillet is normal.

use std::collections::BTreeSet;

use cad_values::Vec3;
use solidcraft_feature_weld::weld::{WeldPick, WeldRecord, WeldSettings};
use solidcraft_feature_weld::weld_joints::{FoundJoint, JointKind, PickedJoint, find_joints, find_joints_among};

use crate::ModelBody;
use crate::weld_build::TOUCH;
use crate::weld_follow::{FollowedWeld, WeldStatus, follow_weld};

/// One joint line between two parts with no weld that joins them: what a weld would run along.
#[derive(Debug, Clone, PartialEq)]
pub struct UnweldedJoint {
    /// `"inside_corner"` or `"flush"`, as the joint finder names it.
    pub kind: &'static str,
    /// The run's two ends.
    pub ends: [[f64; 3]; 2],
    /// How long the run is, mm.
    pub length_mm: f64,
    /// The gap across the joint at the two ends; negative where the parts overlap.
    pub gap: [f64; 2],
}

/// A weld of the design that names a listed pair but does not build: its number and where it
/// stands, so a pair whose only weld is lost or failed is not mistaken for a forgotten one.
#[derive(Debug, Clone, PartialEq)]
pub struct PairWeldStatus {
    pub number: u32,
    /// built, no_longer_fits, lost, ambiguous, failed or suppressed.
    pub status: &'static str,
    /// Why, for every status but built.
    pub why: Option<String>,
}

/// A pair of parts with a joint between them and no weld that joins them.
#[derive(Debug, Clone, PartialEq)]
pub struct UnweldedPair {
    /// The two parts' names.
    pub parts: [String; 2],
    /// The joint lines between them.
    pub joints: Vec<UnweldedJoint>,
    /// Welds of the design that name both parts but do not build.
    pub welds: Vec<PairWeldStatus>,
    /// Every weld that builds on this pair is a tack weld: the pair is held for welding, but the
    /// finished joint still needs its weld.
    pub tacks_only: bool,
}

/// A stretch of a joint line between welded parts that no continuous weld covers (`sealed`).
#[derive(Debug, Clone, PartialEq)]
pub struct UnsealedStretch {
    pub parts: [String; 2],
    /// The stretch's two ends.
    pub ends: [[f64; 3]; 2],
    /// How long the stretch is, mm.
    pub length_mm: f64,
    /// The gap across the joint at the stretch's two ends.
    pub gap: [f64; 2],
}

/// A part the joint finder cannot read, with the reason, so an empty `unwelded` list never hides
/// it.
#[derive(Debug, Clone, PartialEq)]
pub struct UncheckedPart {
    pub name: String,
    pub reason: String,
}

/// What `weld.unwelded` reports.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WeldUnwelded {
    /// Each pair of parts with a joint between them and no weld that joins them, including pairs
    /// held only by tack welds.
    pub unwelded: Vec<UnweldedPair>,
    /// The parts held together by welds: each group is one welded piece. More than one group
    /// means the design is not one welded piece yet.
    pub groups: Vec<Vec<String>>,
    /// The parts the joint finder cannot read, with the reason.
    pub unchecked: Vec<UncheckedPart>,
    /// With `sealed`: every stretch of a joint line between welded parts that no continuous weld
    /// covers. Empty without it.
    pub unsealed: Vec<UnsealedStretch>,
}

/// Where a weld stands on the parts as they are now.
struct Followed {
    number: u32,
    status: &'static str,
    why: Option<String>,
    /// The parts the weld's beads touch (built only): the parts its picks name, and for a spot
    /// weld the sheets found under its places, so a spot picked on its top sheet ties the stack
    /// it sits on.
    touched: BTreeSet<usize>,
    /// The parts its picks name, built or not.
    named: BTreeSet<usize>,
    tack: bool,
    settings: WeldSettings,
}

/// Which parts of `parts` touch and have no weld between them. `reach` is how far apart two parts
/// may be and still count as a joint ([`DEFAULT_REACH_MM`] unless the caller gives its own);
/// `excluded` are pairs that are meant to have no weld, matched by name in either order;
/// `selected`, when given, limits the reported pairs and parts; `suppressed` are the ids of the
/// welds the document's own follower suppresses (a sketch in a left-out feature, a part unfolded
/// flat) — with `weld.suppress`'s own flag they count as not built, so their pairs are still
/// listed. The welds are still followed against every part, so a weld that names an unselected
/// part keeps building. Nothing is built on the design: the welds are followed on the parts as
/// they are, in place, and nothing is saved.
pub fn unwelded(
    parts: &[&ModelBody],
    welds: &[WeldRecord],
    reach: f64,
    excluded: &BTreeSet<[String; 2]>,
    selected: Option<&BTreeSet<String>>,
    suppressed: &BTreeSet<u64>,
    sealed: bool,
) -> Result<WeldUnwelded, String> {
    let excluded: BTreeSet<[String; 2]> = excluded
        .iter()
        .map(|p| {
            let mut pair = p.clone();
            pair.sort();
            pair
        })
        .collect();
    let mut report = WeldUnwelded::default();
    for part in parts {
        if part.body.is_mesh() {
            report.unchecked.push(UncheckedPart { name: part.name.clone(), reason: "a mesh part has no joints".into() });
        }
    }
    let exact: Vec<usize> = (0..parts.len()).filter(|i| !parts[*i].body.is_mesh()).collect();
    let bodies: Vec<_> = exact.iter().map(|&i| &parts[i].body).collect();

    // Where each weld stands on the parts as they are now. A suppressed weld (weld.suppress, W87,
    // or the document's own follower's) is found as it would build, but not built.
    let mut followed: Vec<Followed> = Vec::new();
    for weld in welds {
        let now: FollowedWeld = follow_weld(&weld.settings, parts);
        let held_out = weld.suppressed || suppressed.contains(&weld.id);
        let (status, why) = if held_out { ("suppressed", Some(format!("W{} is suppressed", weld.number))) } else { status_text(&now.status) };
        let built = now.status == WeldStatus::Built && !held_out;
        let named = picks_parts(&weld.settings, parts);
        let mut touched = named.clone();
        if built && weld.settings.weld_type == "spot" {
            touched.extend(spot_sheets(&weld.settings, parts));
        }
        let touched = if built { touched } else { BTreeSet::new() };
        followed.push(Followed { number: weld.number, status, why, touched, named, tack: weld.settings.weld_type == "tack", settings: now.settings });
    }

    // The joints between each pair of parts, cut where another part stands on the run; a pair the
    // finder cannot read is reported on its own, so the rest still comes back.
    let mut joints: Vec<(usize, usize, PickedJoint)> = Vec::new();
    let mut failed: BTreeSet<usize> = BTreeSet::new();
    let mut reduced: BTreeSet<usize> = BTreeSet::new();
    match find_joints_among(&bodies, reach) {
        Ok(found) => {
            for picked in found {
                let [i, j] = picked.parts;
                joints.push((exact[i], exact[j], picked));
            }
        }
        Err(_) => {
            for (a, &i) in exact.iter().enumerate() {
                for &j in exact.iter().skip(a + 1) {
                    match find_joints([&parts[i].body, &parts[j].body], reach) {
                        Ok(found) => {
                            if !found.is_empty() {
                                reduced.insert(i);
                                reduced.insert(j);
                            }
                            for joint in found {
                                joints.push((i, j, PickedJoint { parts: [0, 1], joint, stretch: None, contact: None }));
                            }
                        }
                        Err(_) => {
                            failed.insert(i);
                            failed.insert(j);
                        }
                    }
                }
            }
            for i in failed {
                if !report.unchecked.iter().any(|u| u.name == parts[i].name) {
                    report.unchecked.push(UncheckedPart { name: parts[i].name.clone(), reason: "the joint finder cannot read this part".into() });
                }
            }
            // The pairwise fallback runs without the other parts clipping the runs, so such a
            // pair is reported as unchecked too: a reduced-coverage reply is never mistaken for a
            // fully inspected one.
            for i in reduced {
                if !report.unchecked.iter().any(|u| u.name == parts[i].name) {
                    report.unchecked.push(UncheckedPart {
                        name: parts[i].name.clone(),
                        reason: "the joints from this part were found without the other parts clipping them".into(),
                    });
                }
            }
        }
    }

    // A part whose joints the finder does not read (a tube's curved faces) and that no joint
    // names: named, so an empty `unwelded` list never hides it.
    let in_joint: BTreeSet<usize> = joints.iter().flat_map(|(i, j, _)| [*i, *j]).collect();
    for &i in &exact {
        if !in_joint.contains(&i)
            && parts[i].body.faces(0.01).is_ok_and(|faces| faces.iter().any(|face| face.plane_normal.is_none()))
            && !report.unchecked.iter().any(|u| u.name == parts[i].name)
        {
            report.unchecked.push(UncheckedPart { name: parts[i].name.clone(), reason: "its curved faces are not checked".into() });
        }
    }

    let excluded_pair = |a: usize, b: usize| {
        let mut pair = [parts[a].name.clone(), parts[b].name.clone()];
        pair.sort();
        excluded.contains(&pair)
    };
    // Pairs with joints and no weld that joins them. Tacks hold a pair for welding but do not
    // join it: a pair held only by tacks is still listed, marked `tacks_only`.
    let mut listed: Vec<UnweldedPair> = Vec::new();
    for (i, j, picked) in &joints {
        if excluded_pair(*i, *j) {
            continue;
        }
        let on_pair: Vec<&Followed> = followed.iter().filter(|w| w.touched.contains(i) && w.touched.contains(j)).collect();
        if on_pair.iter().any(|w| !w.tack) {
            continue;
        }
        let line = joint_line(&picked.joint);
        let names = [parts[*i].name.clone(), parts[*j].name.clone()];
        if let Some(entry) = listed.iter_mut().find(|m| m.parts == names) {
            entry.joints.push(line);
            entry.tacks_only |= !on_pair.is_empty();
        } else {
            let welds = followed
                .iter()
                .filter(|w| w.named.contains(i) && w.named.contains(j) && w.status != "built")
                .map(|w| PairWeldStatus { number: w.number, status: w.status, why: w.why.clone() })
                .collect();
            listed.push(UnweldedPair { parts: names, joints: vec![line], welds, tacks_only: !on_pair.is_empty() });
        }
    }
    for pair in &mut listed {
        pair.welds.sort_by_key(|w| w.number);
        pair.welds.dedup_by(|a, b| a.number == b.number);
    }
    report.unwelded = listed;

    // The parts held together by welds: a weld's beads touching two parts joins them, tacks
    // included (they hold the parts in place).
    let mut parent: Vec<usize> = (0..parts.len()).collect();
    for w in &followed {
        let touched: Vec<usize> = w.touched.iter().copied().collect();
        for pair in touched.windows(2) {
            let (a, b) = (find(&mut parent, pair[0]), find(&mut parent, pair[1]));
            if a != b {
                parent[a] = b;
            }
        }
    }
    let mut roots: BTreeSet<usize> = BTreeSet::new();
    for i in 0..parts.len() {
        roots.insert(find(&mut parent, i));
    }
    for root in roots {
        let mut group: Vec<String> = (0..parts.len()).filter(|&i| find(&mut parent, i) == root).map(|i| parts[i].name.clone()).collect();
        group.sort();
        report.groups.push(group);
    }

    // With `sealed`: joint lines of welded pairs that no continuous weld closes. A tack, a spot,
    // a stud or an intermittent weld never seals one; a weld closes the line it runs along, the
    // line opposite it across the standing part when it runs the whole way there, and a short
    // end line joining two closed lines (the issue's answer and the review's rule).
    if sealed {
        // Which joint lines a built continuous weld closes: the line it runs along — both of the
        // joint's faces, or its edge, are the weld's — the line opposite it across the standing
        // part when the weld runs the whole way there, and a short end line that joins two
        // closed lines (the front and back of a wall whose one long side is welded).
        let closes_pair = |w: &Followed, i: usize, j: usize| {
            w.status == "built"
                && !w.tack
                && w.settings.spans.is_none()
                && ["fillet", "butt", "edge"].contains(&w.settings.weld_type.as_str())
                && w.touched.contains(&i)
                && w.touched.contains(&j)
        };
        let mut closed: Vec<bool> = joints
            .iter()
            .map(|(i, j, picked)| followed.iter().any(|w| closes_pair(w, *i, *j) && runs_along(&w.settings, *i, *j, picked, parts)))
            .collect();
        // The line opposite a closed one: the same two parts, parallel to it, no longer than it,
        // with the standing part between the two, and nearer to it than the closed line is long.
        let seeds: Vec<usize> = (0..joints.len()).filter(|&k| closed[k] && joints[k].2.joint.arc.is_none()).collect();
        for &a in &seeds {
            let (ai, aj, ap) = &joints[a];
            for b in 0..joints.len() {
                if closed[b] || b == a {
                    continue;
                }
                let (bi, bj, bp) = &joints[b];
                if (bi, bj) != (ai, aj) || bp.joint.arc.is_some() {
                    continue;
                }
                if let Some(dist) = opposite_line(ap.joint.path, bp.joint.path)
                    && standing_between(ap, bp, dist, (*ai, *aj), parts)
                {
                    closed[b] = true;
                }
            }
        }
        // A short end line that joins two closed lines closes too, and is shorter than both.
        let shut: Vec<usize> = (0..joints.len()).filter(|&k| closed[k] && joints[k].2.joint.arc.is_none()).collect();
        for c in 0..joints.len() {
            if closed[c] || joints[c].2.joint.arc.is_some() {
                continue;
            }
            let ends = joints[c].2.joint.path;
            for (x, &a) in shut.iter().enumerate() {
                for &b in &shut[x + 1..] {
                    if joins_ends(joints[a].2.joint.path, joints[b].2.joint.path, ends)
                        && line_len(ends) + 1e-6 < line_len(joints[a].2.joint.path)
                        && line_len(ends) + 1e-6 < line_len(joints[b].2.joint.path)
                    {
                        closed[c] = true;
                    }
                }
            }
        }
        for (k, (i, j, picked)) in joints.iter().enumerate() {
            if excluded_pair(*i, *j) || closed[k] {
                continue;
            }
            // A pair with no weld that joins it is in `unwelded`, never in `unsealed`.
            if !followed.iter().any(|w| w.status == "built" && !w.tack && w.touched.contains(i) && w.touched.contains(j)) {
                continue;
            }
            let line = joint_line(&picked.joint);
            report.unsealed.push(UnsealedStretch {
                parts: [parts[*i].name.clone(), parts[*j].name.clone()],
                ends: line.ends,
                length_mm: line.length_mm,
                gap: line.gap,
            });
        }
    }

    // The parts named in `selected`, when given: the welds were followed against every part, so
    // only what is reported is cut down.
    if let Some(selected) = selected {
        report.unwelded.retain(|p| p.parts.iter().all(|n| selected.contains(n)));
        report.unchecked.retain(|u| selected.contains(&u.name));
        report.unsealed.retain(|s| s.parts.iter().all(|n| selected.contains(n)));
        for group in &mut report.groups {
            group.retain(|n| selected.contains(n));
        }
        report.groups.retain(|g| !g.is_empty());
    }
    Ok(report)
}

/// The parts the weld's picks name, as indices into `parts`.
fn picks_parts(settings: &WeldSettings, parts: &[&ModelBody]) -> BTreeSet<usize> {
    settings
        .picks
        .values()
        .flatten()
        .filter_map(|pick: &WeldPick| pick.body.as_deref())
        .filter_map(|name| parts.iter().position(|part| part.name == name))
        .collect()
}

/// The sheets under a spot weld's places, when its picks name none of them: the parts a ray from
/// each place into the stack meets within the builder's reach (`weld_import_place`'s rule).
fn spot_sheets(settings: &WeldSettings, parts: &[&ModelBody]) -> BTreeSet<usize> {
    let group = |kind: &str| settings.picks.get(kind).map_or(&[][..], Vec::as_slice);
    let part_of = |pick: &WeldPick| pick.body.as_deref().and_then(|name| parts.iter().position(|part| part.name == name));
    let fixed: Vec<[f64; 3]> = group("point").iter().filter_map(|pick| pick.point).collect();
    let on =
        |at: [f64; 3]| parts.iter().position(|part| !part.body.is_mesh() && part.body.faces_within(at.into(), TOUCH).is_ok_and(|f| !f.is_empty()));
    let clicked = group("point").iter().find(|pick| pick.point.is_none());
    let Some(top) = clicked.and_then(part_of).or_else(|| fixed.first().copied().and_then(on)) else { return BTreeSet::new() };
    let places: Vec<[f64; 3]> =
        if fixed.is_empty() { group("point").iter().filter(|pick| part_of(pick) == Some(top)).filter_map(|pick| pick.face).collect() } else { fixed };
    let mut named: Vec<usize> = Vec::new();
    for part in group("point").iter().chain(group("area")).filter_map(part_of) {
        if part != top && !named.contains(&part) {
            named.push(part);
        }
    }
    let mut below: BTreeSet<usize> = named.iter().copied().collect();
    if named.is_empty() {
        // The builder says which sheets it builds on: the whole stack it accepts, else its first
        // two, so a separate sheet below them is not joined by the spot, and a stack that does
        // build loses none of its sheets.
        let Some(d) = settings.size.get("d").copied() else { return below };
        let named_parts: Vec<(&str, &solidcraft_kernel::Body)> = parts.iter().map(|part| (part.name.as_str(), &part.body)).collect();
        for at in places {
            let Ok(Some(face)) = parts[top].body.face_within(at.into(), TOUCH) else { continue };
            if let Some(order) = solidcraft_feature_weld::weld_build::spot_sheets_used(top, face, &[], false, at, d, &named_parts) {
                below.extend(order.into_iter().skip(1));
            }
        }
    }
    below
}

/// Whether the weld runs along the picked joint: both of the joint's faces, or its edge, are
/// the weld's, on the part each belongs to; the stretch the weld occupies contains the stretch
/// the joint keeps; and the contact the joint's kept stretch lies on is the weld's when the
/// weld names one.
fn runs_along(settings: &WeldSettings, i: usize, j: usize, picked: &PickedJoint, parts: &[&ModelBody]) -> bool {
    let on_part = |part: usize, pick: &WeldPick| pick.body.as_deref() == Some(parts[part].name.as_str());
    let joint = &picked.joint;
    let picks = settings.picks.values().flatten();
    let edge = picks
        .clone()
        .any(|pick| pick.edge.is_some() && joint.edge.1 == pick.index.unwrap_or(usize::MAX) && on_part(if joint.edge.0 == 0 { i } else { j }, pick));
    let both_faces = joint.faces.iter().all(|face| {
        picks
            .clone()
            .any(|pick| pick.face.is_some() && face.face == pick.index.unwrap_or(usize::MAX) && on_part(if face.part == 0 { i } else { j }, pick))
    });
    // a butt weld picked by its two end faces: the flush lines that are the ends' edges are the
    // weld's too, though the joint's own faces are the outer faces the end faces sit between.
    // Across the joint's gap a line sits that far off the far end face.
    let butt_ends = settings.weld_type == "butt"
        && joint.kind == JointKind::Flush
        && [[i, j], [j, i]].iter().any(|&[a, b]| {
            let spans = |part: usize, slack: f64| {
                picks.clone().filter(|pick| pick.face.is_some() && on_part(part, pick)).any(|pick| {
                    let index = pick.index.unwrap_or(usize::MAX);
                    let on = |p: [f64; 3]| parts[part].body.point_lies_on_face(index, Vec3::from(p), slack).ok().flatten().is_some();
                    let [s, e] = joint.path;
                    let mid = [(s[0] + e[0]) / 2.0, (s[1] + e[1]) / 2.0, (s[2] + e[2]) / 2.0];
                    [s, mid, e].iter().all(|&p| on(p))
                })
            };
            spans(a, TOUCH) && spans(b, TOUCH + joint.gap[0].max(joint.gap[1]))
        });
    if !edge && !both_faces && !butt_ends {
        return false;
    }
    let weld_run = settings.stretch.unwrap_or([0.0, 1.0]);
    let joint_run = picked.stretch.unwrap_or([0.0, 1.0]);
    if weld_run[0] > joint_run[0] + 1e-6 || joint_run[1] > weld_run[1] + 1e-6 {
        return false;
    }
    match (settings.contact, picked.contact) {
        (Some(weld), Some(joint)) => weld == joint,
        _ => true,
    }
}

/// The square length of `v`.
fn sq3(v: [f64; 3]) -> f64 {
    v[0] * v[0] + v[1] * v[1] + v[2] * v[2]
}

/// The length of the line `path` runs along.
fn line_len(path: [[f64; 3]; 2]) -> f64 {
    sq3([path[1][0] - path[0][0], path[1][1] - path[0][1], path[1][2] - path[0][2]]).sqrt()
}

/// Whether `p` and `q` are the same point, to a micron.
fn same_point(p: [f64; 3], q: [f64; 3]) -> bool {
    sq3([p[0] - q[0], p[1] - q[1], p[2] - q[2]]) < 1e-12
}

/// Whether the line `c` joins lines `a` and `b`: one end of `c` is an end of `a` and the other
/// an end of `b`, in either order.
fn joins_ends(a: [[f64; 3]; 2], b: [[f64; 3]; 2], c: [[f64; 3]; 2]) -> bool {
    [(0usize, 1usize), (1, 0)]
        .iter()
        .any(|&(x, y)| (same_point(c[x], a[0]) || same_point(c[x], a[1])) && (same_point(c[y], b[0]) || same_point(c[y], b[1])))
}

/// Whether the line `b` is the line opposite the closed line `a`: parallel to it, no longer
/// than it, both its ends falling between `a`'s two ends, and nearer to it than `a` is long.
/// The distance between the two lines, for the nudge into the standing part.
fn opposite_line(a: [[f64; 3]; 2], b: [[f64; 3]; 2]) -> Option<f64> {
    let ad = [a[1][0] - a[0][0], a[1][1] - a[0][1], a[1][2] - a[0][2]];
    let bd = [b[1][0] - b[0][0], b[1][1] - b[0][1], b[1][2] - b[0][2]];
    let cross = [ad[1] * bd[2] - ad[2] * bd[1], ad[2] * bd[0] - ad[0] * bd[2], ad[0] * bd[1] - ad[1] * bd[0]];
    if sq3(cross) > 1e-6 * sq3(ad) * sq3(bd) {
        return None;
    }
    if line_len(b) > line_len(a) + 1e-6 {
        return None;
    }
    let len = sq3(ad).sqrt();
    let dir = [ad[0] / len, ad[1] / len, ad[2] / len];
    // both of `b`'s ends, projected onto the line through `a`, fall between `a`'s two ends
    for end in b {
        let s = (end[0] - a[0][0]) * dir[0] + (end[1] - a[0][1]) * dir[1] + (end[2] - a[0][2]) * dir[2];
        if s < -1e-6 || s > len + 1e-6 {
            return None;
        }
    }
    // the distance between the parallel lines, from `b`'s start to the line through `a`
    let w = [b[0][0] - a[0][0], b[0][1] - a[0][1], b[0][2] - a[0][2]];
    let cross_w = [w[1] * ad[2] - w[2] * ad[1], w[2] * ad[0] - w[0] * ad[2], w[0] * ad[1] - w[1] * ad[0]];
    let dist = sq3(cross_w).sqrt() / len;
    if dist + 1e-6 < len { Some(dist) } else { None }
}

/// Whether a part of the pair stands between the closed line `a` and the line opposite it `b`:
/// the point between the two, nudged into the corner's air by a quarter of the distance between
/// the lines, at most 0.5 mm, is inside the part's material — the standing part of a wall, not
/// the air across a hollow or between two feet.
fn standing_between(a: &PickedJoint, b: &PickedJoint, dist: f64, pair: (usize, usize), parts: &[&ModelBody]) -> bool {
    let [s, e] = a.joint.path;
    let [s2, e2] = b.joint.path;
    let mid = [(s[0] + e[0] + s2[0] + e2[0]) / 4.0, (s[1] + e[1] + s2[1] + e2[1]) / 4.0, (s[2] + e[2] + s2[2] + e2[2]) / 4.0];
    let air = a.joint.air;
    let nudge = (0.25 * dist).min(0.5) / sq3(air).sqrt();
    let p = [mid[0] + air[0] * nudge, mid[1] + air[1] * nudge, mid[2] + air[2] * nudge];
    [pair.0, pair.1].iter().any(|&i| parts[i].body.contains(cad_values::Vec3::from(p)))
}

fn joint_line(joint: &FoundJoint) -> UnweldedJoint {
    let length_mm = match &joint.arc {
        Some(arc) => arc.radius * arc.sweep,
        None => {
            let [a, b] = joint.path;
            (b[0] - a[0]).mul_add(b[0] - a[0], (b[1] - a[1]).mul_add(b[1] - a[1], (b[2] - a[2]) * (b[2] - a[2]))).sqrt()
        }
    };
    UnweldedJoint {
        kind: match joint.kind {
            JointKind::InsideCorner => "inside_corner",
            JointKind::Flush => "flush",
        },
        ends: joint.path,
        length_mm,
        gap: joint.gap,
    }
}

fn status_text(status: &WeldStatus) -> (&'static str, Option<String>) {
    match status {
        WeldStatus::Built => ("built", None),
        WeldStatus::NoLongerFits { why, .. } => ("no_longer_fits", Some(why.clone())),
        WeldStatus::Lost(why) => ("lost", Some(why.clone())),
        WeldStatus::Ambiguous { why, .. } => ("ambiguous", Some(why.clone())),
        WeldStatus::Failed(why) => ("failed", Some(why.clone())),
        WeldStatus::Suppressed(why) => ("suppressed", Some(why.clone())),
    }
}

fn find(parent: &mut [usize], mut x: usize) -> usize {
    while parent[x] != x {
        parent[x] = parent[parent[x]];
        x = parent[x];
    }
    x
}

#[cfg(test)]
#[path = "weld_unwelded_tests.rs"]
mod tests;
