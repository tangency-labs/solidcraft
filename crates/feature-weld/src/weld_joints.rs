//! Joints between two parts, for picking a weld's place (Q79: joint finding is part of picking,
//! no tool of its own). Picking two parts, or two faces, asks [`find_joints`] where a weld could
//! run between them; the app highlights what it finds and the user makes each weld (Q44), or all of them at once (T265). A found
//! joint carries no proposed weld type: the panel keeps the last used one (Q211).
//!
//! Two kinds, read from planar faces and straight edges of the parts as they are placed:
//!
//! - [`JointKind::InsideCorner`]: a straight edge of one part lies on a planar face of the other
//!   (within the reach asked), the face beside the edge facing that face and the other face beside
//!   it rising from it: the inside corner of a T, corner or lap joint, where a fillet goes.
//! - [`JointKind::Flush`]: an edge of each part side by side, a face beside each facing the other
//!   across the gap and the other faces beside them pointing the same way: a butt joint seen from
//!   one face, an edge joint, the flush outside of a corner joint.
//!
//! Each joint gives the gap across it at the two ends of its run, signed (negative where the
//! parts overlap), for the weld to apply the tolerance rule (Q135, Q190) to; finding applies none.
//!
//! Two plates set edge to edge (a box corner) have two joints along the one line, the inside and
//! the outside corner; each is found once, not once from each plate's edge.
//!
//! An inside corner the two parts close within the reach is no joint: a tab through a slot with
//! clearance has its upright edges in the slot against the slot's ends, but the clearance round
//! them is no room for a weld; only the tab's sides on the plate's faces are found (T264).
//!
//! [`find_joints`] sees two parts. [`find_joints_among`] takes every part picked and cuts each
//! run where another of them stands on it (a plate standing in a wall's corner on a base, a
//! gusset), so no run goes through a third part, and says which stretch of the run is kept.
//!
//! [`welds_on_joints`] makes one weld of the current settings on each joint the user left ticked
//! (T265: weld all found joints), its picks the joint's two faces and its stretch the one kept.
//!
//! The search is the kernel's (`solidcore-ops`' `edge_contacts`, through [`Body::contacts_with`],
//! [`open_stretches_among`] and [`Body::open_stretches`], which also cuts an inside corner's run
//! set off its corner), and where a kept stretch lies along its run, and how far and where the run
//! is set off its corner, is solidcore's maths ([`run::fractions`],
//! [`run::corner_standoff`], [`run::off_corner`]): this module only names what they find, as apps
//! compute no geometry.
//!
//! # Not covered
//!
//! Curved faces and curved edges are searched only for flush runs round a bend (two flanges bent
//! round the same corner, with their [`FoundJoint::arc`]); tubes and pipes are not yet, and a mesh
//! part has no joints.

use cad_geom::run;
use cad_values::Vec3;
use solidcraft_kernel::{Body, Contact, ContactKind, Result, RunArc, open_stretches_among};

use crate::weld::{WeldPick, WeldSettings};
use crate::weld_build::{boxes_beyond, on_mitre, pair_once};
use crate::weld_groove::MARK_HEIGHT;
use crate::weld_tab_slot::{lid_between_walls, tab_in_slot};

mod cut_open;

/// How far apart parts may be for their joint to be found: AWS D1.1's largest fillet root
/// opening (D1.1:2025 7.21.1; 2000: 5.22.1), the widest gap the weld tolerances build.
pub const DEFAULT_REACH_MM: f64 = 5.0;

/// The widest gap a weld may bridge between its parts, and the standard that allows it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GapLimit {
    /// The gap, mm.
    pub mm: f64,
    /// Where it comes from: standard, edition, table or clause, and row.
    pub source: &'static str,
}

/// The widest gap (root opening) the welding standards allow for the weld `settings` describe,
/// between parts the thinner of which is `thickness` mm thick where known: the larger of ISO 9692
/// (-1:2004, -2:2023 FDIS) and AWS D1.1:2025, whatever the process (AlexanderMech, 14 Dec 2026). A
/// fillet's or a tack's comes from its own standard at level D ([`crate::weld_tolerance`]), as
/// its builder refuses past it. `None` for a weld with no gap between parts: spot and seam (their
/// own fit-up notices), stud, surfacing.
// shortcut: thickness picks rows only where the gap changes with it (square); the other rows'
// thickness ranges are not checked, so a 2 mm V plate takes the V row
pub fn max_gap(settings: &WeldSettings, thickness: Option<f64>) -> Option<GapLimit> {
    use crate::weld::{BACKING_ROOTS, FLARE_GROOVES};
    use crate::weld_tolerance::{Band, Deviation, Family, Joint, Level, Sizes};
    let limit = |mm: f64, source: &'static str| Some(GapLimit { mm, source });
    // (AWS's own inch value in an AWS document of an inch design, W31)
    let family = settings.family();
    let fit_up = family.aws_size(3.0, DEFAULT_REACH_MM);
    match settings.weld_type.as_str() {
        // ISO 5817 / ISO 10042 row 3.2 at level D for the weld's throat, or AWS D1.1's 5 mm. ISO
        // 9692-1:2004 Tables 3 and 4 recommend 2 mm at most. (AWS's 8 mm only where both parts are known to be heavy)
        "fillet" => {
            let a = crate::weld_build::fillet_throat(settings);
            let sizes = Sizes { t: thickness.unwrap_or(f64::INFINITY), a, ..Sizes::default() };
            match settings.tolerance(Joint::Fillet, Deviation::Gap, sizes, Level::D) {
                Some(Band { refused_past: Some(mm), source, .. }) if a.is_some() => limit(mm, source),
                _ => limit(fit_up, "AWS D1.1:2025 7.21.1, fillet weld assembly"),
            }
        }
        // a tack has no throat to read ISO 5817 row 3.2 at: AWS's
        "tack" => limit(fit_up, "AWS D1.1:2025 7.21.1, fillet weld assembly"),
        // ISO 9692-1:2004 Table 1 ref. 1.1 (raised edges) gives no gap: AlexanderMech's 8 mm
        "edge" => limit(8.0, "no standard gives an edge weld's gap"),
        "plug" => limit(family.aws_size(1.0, 2.0), "AWS D1.1:2025 7.21.1.1, faying surfaces of plug and slot welds"),
        // R = 0 as detailed, +3 as fit-up (SMAW, GMAW, FCAW; SAW +2)
        "butt" if settings.groove == "flare_bevel" => limit(family.aws_size(2.0, 3.0), "AWS D1.1:2025 Figure 5.2, BTC-P10, root opening as fit-up"),
        "butt" if FLARE_GROOVES.contains(&settings.groove.as_str()) => {
            limit(family.aws_size(2.0, 3.0), "AWS D1.1:2025 Figure 5.2, B-P11, root opening as fit-up")
        }
        "butt" => {
            let backing = BACKING_ROOTS.contains(&settings.root.as_str());
            let groove = butt_gap(settings.groove.as_str(), settings.both_sides, backing, thickness, family);
            // a partial penetration groove: AWS's root opening where it is wider
            let partial = if backing && thickness.is_some_and(|t| t >= family.aws_size(48.0, 75.0) - crate::weld_tolerance::READ) {
                let source = if family == Family::AwsInch {
                    "AWS D1.1:2025 7.21.2, partial joint penetration groove, parts 3 in or thicker on backing"
                } else {
                    "AWS D1.1:2025 7.21.2, partial joint penetration groove, parts 75 mm or thicker on backing"
                };
                GapLimit { mm: family.aws_size(5.0, 8.0), source }
            } else {
                GapLimit { mm: fit_up, source: "AWS D1.1:2025 7.21.2, partial joint penetration groove weld assembly" }
            };
            Some(if settings.penetration == "partial" && groove.mm < partial.mm { partial } else { groove })
        }
        _ => None,
    }
}

/// The thickest plates (mm) ISO 9692-1:2004 Table 1 gives a square preparation a gap in, welded from one side (ref. 1.2.2).
pub(crate) const SQUARE_UP_TO_MM: f64 = 15.0;

/// The widest root gap for a full penetration groove `groove` (an X or a K is welded from both
/// sides), on a backing strip or spacer (`backing`), between plates the thinner of which is
/// `thickness`: the larger of ISO 9692-1:2004 Tables 1 and 2 (ISO/FDIS 9692-2:2023 Table 1 where
/// wider) and AWS D1.1:2025 Figure 5.1, read as its largest root opening R plus its as-fit-up
/// tolerance (5.4.1.8). AWS prequalifies no open root welded from one side only, so there ISO's.
/// `family`: whose limits the weld follows, AWS's rows in inches for [`Family::AwsInch`] (pages 86 to 96; in mm, 97 to 107).
///
/// [`Family::AwsInch`]: crate::weld_tolerance::Family::AwsInch
fn butt_gap(groove: &str, both_sides: bool, backing: bool, thickness: Option<f64>, family: crate::weld_tolerance::Family) -> GapLimit {
    let g = |mm: f64, source: &'static str| GapLimit { mm, source };
    let upto = |t: f64| thickness.is_none_or(|th| th <= t + crate::weld_tolerance::READ);
    // a row of AWS's: its gap in mm or in sixteenths of an inch, and how it is made up
    macro_rules! aws {
        ($row:literal, $mm:literal ($metric:literal), $sixteenths:literal ($inches:literal)) => {
            g(
                family.aws_size($sixteenths, $mm),
                if family == crate::weld_tolerance::Family::AwsInch {
                    concat!("AWS D1.1:2025 Figure 5.1, ", $row, " (", $inches, ")")
                } else {
                    concat!("AWS D1.1:2025 Figure 5.1, ", $row, " (", $metric, ")")
                },
            )
        };
    }
    if backing {
        match groove {
            "v" => return aws!("B-U2-S", 22.0("R = 16, as fit-up +6"), 14.0("R = 5/8 in, as fit-up +1/4 in")),
            "x" => return aws!("B-U3a-S on a spacer", 22.0("R = 16, as fit-up +6"), 14.0("R = 5/8 in, as fit-up +1/4 in")),
            "bevel" | "hy" => return aws!("B-U4a(-S)", 16.0("R = 10, as fit-up +6"), 10.0("R = 3/8 in, as fit-up +1/4 in")),
            "k" => return aws!("TC-U5a on a spacer", 16.0("R = 10, as fit-up +6"), 10.0("R = 3/8 in, as fit-up +1/4 in")),
            "square" if upto(family.aws_size(6.0, 10.0)) => {
                let row = aws!("B-L1a(-GF)", 16.0("R = t, as fit-up +6"), 10.0("R = t, as fit-up +1/4 in"));
                return g(thickness.map_or(row.mm, |t| t + family.aws_size(4.0, 6.0)), row.source);
            }
            _ => {}
        }
    }
    if both_sides || matches!(groove, "x" | "k" | "uu" | "jj") {
        return match groove {
            "square" if upto(family.aws_size(6.0, 10.0)) => {
                aws!("B-L1b-GF", 5.0("R = 0 to 3, as fit-up +2"), 3.0("R = 0 to 1/8 in, as fit-up +1/16 in"))
            }
            "square" if upto(family.aws_size(10.0, 16.0)) => aws!("B-L1a-S", 2.0("R = 0, as fit-up +2"), 1.0("R = 0, as fit-up +1/16 in")),
            "square" => g(0.0, "ISO 9692-1:2004, Table 2, ref. 2.1; AWS D1.1:2025 Figure 5.1 (none over 16 mm thick)"),
            "v" | "y" => aws!("B-U2(-GF)", 5.0("R = 0 to 3, as fit-up +2"), 3.0("R = 0 to 1/8 in, as fit-up +1/16 in")),
            "u" => aws!("B-U6", 5.0("R = 0 to 3, as fit-up +2"), 3.0("R = 0 to 1/8 in, as fit-up +1/16 in")),
            // shortcut: a T or corner joint's; between level plates a J ends at 5 mm (B-U8; the 2000 edition gave B-U8-S
            // +6 as well). Give the joint's kind here if 5 to 6 mm is to be refused there
            "j" => aws!("TC-U8a-S", 6.0("R = 0, as fit-up +6"), 4.0("R = 0, as fit-up +1/4 in")),
            "x" => aws!("B-U3b", 5.0("R = 0 to 3, as fit-up +2"), 3.0("R = 0 to 1/8 in, as fit-up +1/16 in")),
            "k" => aws!("B-U5a", 5.0("R = 0 to 3, as fit-up +2"), 3.0("R = 0 to 1/8 in, as fit-up +1/16 in")),
            "uu" => aws!("B-U7", 5.0("R = 0 to 3, as fit-up +2"), 3.0("R = 0 to 1/8 in, as fit-up +1/16 in")),
            "jj" => aws!("B-U9", 5.0("R = 0 to 3, as fit-up +2"), 3.0("R = 0 to 1/8 in, as fit-up +1/16 in")),
            // bevel, half-Y
            _ => aws!("B-U4b-S", 6.0("R = 0, as fit-up +6"), 4.0("R = 0, as fit-up +1/4 in")),
        };
    }
    match groove {
        "square" => match thickness {
            Some(t) if t <= 3.0 => g(t, "ISO 9692-1:2004, Table 1, ref. 1.2.1 (b ≈ t)"),
            Some(t) if t <= 8.0 => g(8.0, "ISO 9692-1:2004, Table 1, ref. 1.2.2"),
            Some(t) if backing && t <= 12.0 => g((t / 2.0).min(5.0), "ISO/FDIS 9692-2:2023, Table 1, ref. 1.1 (b ≤ t/2, at most 5)"),
            Some(t) if t <= SQUARE_UP_TO_MM => g(1.0, "ISO 9692-1:2004, Table 1, ref. 1.2.2 (over 8, to 15 mm thick)"),
            // (no row gives a gap there, an electron beam's refs. 1.2.3 and 1.2.4 neither: the thick plates' own
            // stays, and the builder tells it)
            Some(_) => g(1.0, "ISO 9692-1:2004, Table 1, ref. 1.2.2 (which ends at 15 mm thick)"),
            None => g(8.0, "ISO 9692-1:2004, Table 1, ref. 1.2.2"),
        },
        "v" => g(4.0, "ISO 9692-1:2004, Table 1, ref. 1.3"),
        "y" => g(4.0, "ISO 9692-1:2004, Table 1, ref. 1.5"),
        "u" => g(4.0, "ISO 9692-1:2004, Table 1, ref. 1.8"),
        "j" => g(4.0, "ISO 9692-1:2004, Table 1, ref. 1.11"),
        // bevel, half-Y
        _ => g(4.0, "ISO 9692-1:2004, Table 1, ref. 1.9"),
    }
}

/// What a found joint is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JointKind {
    /// T, corner or lap: an edge of one part on a face of the other, in an inside corner.
    InsideCorner,
    /// Butt or edge joint: an edge of each part side by side, the faces beside them flush.
    Flush,
}

/// Face `face` (record index) of `parts[part]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PartFace {
    /// Which of the two parts: 0 or 1, as passed to [`find_joints`].
    pub part: usize,
    /// The face's record index in that part.
    pub face: usize,
}

/// A place between two parts where a weld can run.
#[derive(Clone, Debug, PartialEq)]
pub struct FoundJoint {
    /// Whether it is an inside corner or a flush joint.
    pub kind: JointKind,
    /// Inside corner: the face the edge lies against, then the face rising from the edge.
    /// Flush: the two flush faces beside the joint, part 0's first.
    pub faces: [PartFace; 2],
    /// `(part, record edge)`: the edge lying on the other part (inside corner), part 0's edge (flush).
    pub edge: (usize, usize),
    /// The run along that edge where the joint is, its two ends.
    pub path: [[f64; 3]; 2],
    /// The arc the run turns along between its two ends, where flush edges go round a bend (a
    /// flanged sheet's corner); None for a straight run.
    pub arc: Option<RunArc>,
    /// The gap across the joint at the path's two ends; negative where the parts overlap.
    pub gap: [f64; 2],
    /// The unit direction off the path into the open space where the weld lies: into the inside
    /// corner, or out of the flush faces.
    pub air: [f64; 3],
}

/// A joint between two of the parts given to [`find_joints_among`].
#[derive(Clone, Debug, PartialEq)]
pub struct PickedJoint {
    /// The two parts, as indices into the parts given; the joint's `part` 0 and 1 are these.
    pub parts: [usize; 2],
    /// The joint, its path a stretch no other given part stands on.
    pub joint: FoundJoint,
    /// Where another part cut the joint: the stretch kept, its start and end as fractions of the
    /// run [`find_joints`] gives for the two parts alone. None: the whole run.
    pub stretch: Option<[f64; 2]>,
    /// Where the joint's two faces meet in more than one run (a wall's edge crossing a hole in the
    /// face it stands on): `[place, runs]`, which of those runs this is, counted from 0 in
    /// [`find_joints`]' order, and how many there are. None where they meet once.
    pub contact: Option<[usize; 2]>,
}

/// Why [`welds_on_joints`] gave a found joint no weld.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotApplied {
    /// The weld type is not made along a joint: plug, spot, seam, stud and surfacing welds are
    /// placed on a face, a point or an area.
    NotAlongAJoint,
    /// The weld type does not go in this kind of joint: a fillet in a flush joint, a butt or edge
    /// weld in an inside corner.
    WrongJoint,
    /// The joint names a part the call was given no name for.
    NoPartName,
    /// No point beside the joint's run lies on one of its two faces as the kernel bounds it, so
    /// the face cannot be picked.
    NoPointOnFace,
    /// The joint is another seam round a flush tab in a slot that a joint given before it already
    /// welds: a butt or edge weld there runs all round the slot (T264), so the slot gets one.
    SameSlot,
    /// The joint is another side of a box section's mitre that a joint given before it already welds: a butt or edge
    /// weld there runs all round the seam (W118), so the mitre gets one.
    SameMitre,
    /// The joint's run goes round a bend: welds are made along straight runs only so far.
    RoundABend,
    /// A fillet's joint shorter than the fillet's leg: a sliver of a run (a tube's rounded corner
    /// beside a mitre, a 0.4 mm end of a cut run), where the bead would be a lump no longer than
    /// it is wide, and whose faces are too narrow for the leg.
    ShorterThanALeg,
    /// An inside corner whose weld space is already inside one of the parts: an edge buried in
    /// the other part, like a mitred tube wall's end lying against the next tube's wall in its
    /// own plane (Test_Frame), where no bead can be laid.
    InsideAPart,
}

/// The welds the current settings make on the picked joints (T265: weld all found joints).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct JointWelds {
    /// `(joint, settings)`: each joint given (its index) that the weld type goes in, and the
    /// settings of its weld.
    pub welds: Vec<(usize, WeldSettings)>,
    /// `(joint, why)`: the joints given that got no weld, in order.
    pub not_applied: Vec<(usize, NotApplied)>,
}

/// The pick group a weld of `weld_type` names its joint's two faces in, and the kinds of joint it
/// goes in; None for a type not made along a joint.
pub(crate) fn joint_group(weld_type: &str) -> Option<(&'static str, &'static [JointKind])> {
    match weld_type {
        "fillet" => Some(("line", &[JointKind::InsideCorner])),
        "butt" => Some(("groove", &[JointKind::Flush])),
        "edge" => Some(("line", &[JointKind::Flush])),
        "tack" => Some(("line", &[JointKind::InsideCorner, JointKind::Flush])),
        _ => None,
    }
}

/// One weld of `template` on each of `joints` that its type goes in (T265; Q212 a: the same
/// settings on other picked joints). The app passes the joints the user left ticked and gives each
/// weld the next number. Each weld's picks are its joint's two faces, the face of
/// the part given first to [`find_joints_among`] first: the part's name in `names` (indexed as the
/// parts given there), the face's record index and a point of the face across from the run's
/// middle, inside the face's bounds as the kernel decides it ([`point_beside`]); [`joint_of`] finds
/// the joint again from them. They replace the picks of `template` in the type's group (`line`, or
/// `groove` for a butt weld); the other groups are dropped. Its `stretch` and `contact` are the joint's. A fillet goes in inside
/// corners, butt and edge welds in flush joints, a tack in either; plug, spot, seam, stud and
/// surfacing welds are not made along a joint. All around is off: each joint has its own weld, and all around
/// each of them would lay the whole ring. The seams round a flush tab in a slot get one butt
/// or edge weld, on the first of them: it runs all round the slot (T264); so do the sides of a box section's
/// mitre (W118). Nothing is built: each
/// weld builds from its settings as one picked by hand.
pub fn welds_on_joints(template: &WeldSettings, joints: &[PickedJoint], parts: &[&Body], names: &[&str]) -> JointWelds {
    let mut out = JointWelds::default();
    let Some((group, kinds)) = joint_group(&template.weld_type) else {
        out.not_applied = (0..joints.len()).map(|i| (i, NotApplied::NotAlongAJoint)).collect();
        return out;
    };
    // the mitres welded all round: their two parts, and the first one's cut face
    let mut round: Vec<([usize; 2], usize)> = Vec::new();
    for (i, picked) in joints.iter().enumerate() {
        if !kinds.contains(&picked.joint.kind) {
            out.not_applied.push((i, NotApplied::WrongJoint));
            continue;
        }
        if picked.joint.arc.is_some() {
            out.not_applied.push((i, NotApplied::RoundABend));
            continue;
        }
        let [a, b] = picked.joint.path;
        let run = [0, 1, 2].map(|k| b[k] - a[k]);
        // shortcut: the leg at a right angle (a·√2 from a throat); an acute corner's leg is
        // shorter, so a run a little longer than its own leg there is skipped too. Upgrade with the
        // corner's angle if such joints are wanted
        let leg = template.size.get("z").copied().or_else(|| template.size.get("a").map(|a| a * std::f64::consts::SQRT_2));
        if template.weld_type == "fillet" && leg.is_some_and(|leg| dot(run, run).sqrt() < leg) {
            out.not_applied.push((i, NotApplied::ShorterThanALeg));
            continue;
        }
        let middle = [0, 1, 2].map(|k| 0.5 * (a[k] + b[k]));
        if picked.joint.kind == JointKind::InsideCorner && in_a_part(picked, parts, middle, leg) {
            out.not_applied.push((i, NotApplied::InsideAPart));
            continue;
        }
        let mut faces = picked.joint.faces;
        faces.sort_by_key(|f| f.part);
        let named = picked.parts.map(|at| parts.get(at).zip(names.get(at)));
        let [Some(first), Some(second)] = named else {
            out.not_applied.push((i, NotApplied::NoPartName));
            continue;
        };
        let tol = tolerance(&[*first.0, *second.0]);
        let picks: Option<Vec<WeldPick>> = faces
            .iter()
            .map(|face| {
                let (part, name) = if face.part == 0 { first } else { second };
                // set off the corner's line into its own face, where that stays on the face: beside the
                // run's middle, or where the face is cut away there, the middle of a part of the run
                let inset = |stretch: [f64; 2]| -> Option<[f64; 3]> {
                    let joint = cut(&picked.joint, stretch);
                    let beside = point_beside(part, face.face, &joint, tol)?;
                    part.point_lies_on_face(face.face, Vec3::from(into_face(part, face.face, beside, &joint)), tol).ok().flatten().map(Into::into)
                };
                let point = PICK_STRETCHES.into_iter().find_map(inset).or_else(|| point_beside(part, face.face, &picked.joint, tol))?;
                Some(WeldPick {
                    point: None,
                    edge: None,
                    face: Some(point),
                    body: Some((*name).to_owned()),
                    index: Some(face.face),
                    name: None,
                    from_edges: None,
                    source: None,
                })
            })
            .collect();
        let Some(picks) = picks else {
            out.not_applied.push((i, NotApplied::NoPointOnFace));
            continue;
        };
        if matches!(template.weld_type.as_str(), "butt" | "edge")
            && (welded_round_slot(&out, group, &picks, [*first.0, *second.0], faces)
                || down_a_lid_s_corner(joints, picked, [*first.0, *second.0], faces))
        {
            out.not_applied.push((i, NotApplied::SameSlot));
            continue;
        }
        // (on a stretch beside a part standing on it a weld lies on its own side alone)
        if matches!(template.weld_type.as_str(), "butt" | "edge")
            && picked.stretch.is_none()
            && let Some(cut) = ring_cut(&picked.joint, &picks, [(*first.1, *first.0), (*second.1, *second.0)], template.weld_type == "butt")
        {
            if round.contains(&(picked.parts, cut)) {
                out.not_applied.push((i, NotApplied::SameMitre));
                continue;
            }
            round.push((picked.parts, cut));
        }
        let mut settings = template.clone();
        settings.picks = [(group.to_owned(), picks)].into_iter().collect();
        settings.stretch = picked.stretch;
        let own = EVERY_PIECE && template.weld_type == "fillet";
        settings.contact = picked.contact.or_else(|| if own { own_piece([*first.0, *second.0], &picked.joint) } else { None });
        settings.all_around = false;
        out.welds.push((i, settings));
    }
    out
}

/// Whether a fillet on a wall and one piece of the face under it, cut by a groove or a split right across, is laid on
/// every piece (W653, answer B). False: on the piece clicked, the others told (answer A, as on a notched lap).
pub(crate) const EVERY_PIECE: bool = false;

/// The mark of a weld on `joint` between `parts` alone, where its edge runs on over other faces: the one run its two
/// faces make ([`WeldSettings::contact`]), so that it is not laid on the others too. `None` where it has none.
pub(crate) fn own_piece(parts: [&Body; 2], joint: &FoundJoint) -> Option<[usize; 2]> {
    let beside = |j: &FoundJoint| j.kind == joint.kind && j.edge == joint.edge && j.faces != joint.faces;
    find_joints(parts, DEFAULT_REACH_MM).is_ok_and(|all| all.iter().any(beside)).then_some([0, 1])
}

/// The cut face of the first of `parts` where a weld on `joint`, picked by `picks`, runs all round a box section's mitre
/// (W118); `None` anywhere else.
fn ring_cut(joint: &FoundJoint, picks: &[WeldPick], parts: [(&str, &Body); 2], butt: bool) -> Option<usize> {
    let skin = joint.faces.iter().find(|f| f.part == 0)?.face;
    let cut = parts[0].1.topology().edge_faces(joint.edge.1).into_iter().find(|&f| f != skin)?;
    let read: Vec<(&str, usize, bool, [f64; 3])> = picks.iter().filter_map(|p| Some((p.body.as_deref()?, p.index?, false, p.face?))).collect();
    (crate::weld_mitre::seam_is_ring(parts[0].1, cut) && on_mitre(&parts, &read, butt)).then_some(cut)
}

/// Whether a weld in `out` already has `picks` (the same faces of the same parts) and is read, at
/// its own picked points, as a flush tab in a slot ([`tab_in_slot`]): that weld builds all round
/// the slot, so this seam is in it. A weld whose own read fails builds on its seam alone and
/// covers no other. `parts` the two parts, `faces` their faces, part 0's first, as `picks` holds
/// them.
fn welded_round_slot(out: &JointWelds, group: &str, picks: &[WeldPick], parts: [&Body; 2], faces: [PartFace; 2]) -> bool {
    // a lid between a folded box's walls has a rim of its own on each side: the lid's top alone is the
    // same (W419)
    let on_lid = |k: usize| {
        let shares = |p: &Vec<WeldPick>| {
            p.len() == picks.len() && p.iter().zip(picks).enumerate().all(|(i, (a, b))| a.body == b.body && (i != k || a.index == b.index))
        };
        out.welds.iter().filter_map(|(_, w)| w.picks.get(group)).any(shares)
            && lid_between_walls(parts[1 - k], parts[k], faces[k].face).ok().flatten().is_some()
    };
    if (0..2).any(on_lid) {
        return true;
    }
    let same = |p: &&Vec<WeldPick>| p.len() == picks.len() && p.iter().zip(picks).all(|(a, b)| a.body == b.body && a.index == b.index);
    out.welds.iter().filter_map(|(_, w)| w.picks.get(group).filter(same)).any(|earlier| {
        let [Some(a), Some(b)] = [0, 1].map(|k| earlier.get(k).and_then(|p| p.face)) else {
            return false;
        };
        let at = [a, b];
        (0..2).any(|k| tab_in_slot(parts[k], faces[k].face, at[k], parts[1 - k], faces[1 - k].face).ok().flatten().is_some())
    })
}

/// Whether `picked` runs down a corner of a lid let in flush between the other part's walls, where the lid's
/// side is level with a wall's end: it lies in the gap that the weld round the lid's top fills, corners
/// included (W419), and one of `joints` is that top's. `parts` and `faces` as [`welded_round_slot`] takes them.
fn down_a_lid_s_corner(joints: &[PickedJoint], picked: &PickedJoint, parts: [&Body; 2], faces: [PartFace; 2]) -> bool {
    (0..2).any(|k| {
        let side = faces[k].face;
        let on_top = |top: usize| {
            joints.iter().any(|j| {
                j.parts == picked.parts && j.joint.kind == JointKind::Flush && j.joint.faces.iter().any(|f| f.part == faces[k].part && f.face == top)
            })
        };
        parts[k].edge_faces_and_points().iter().filter(|(of, _)| of.contains(&(side as u32))).any(|(of, _)| {
            of.iter()
                .map(|&f| f as usize)
                .any(|top| top != side && on_top(top) && lid_between_walls(parts[1 - k], parts[k], top).ok().flatten().is_some())
        })
    })
}

/// The joint a weld from [`welds_on_joints`] runs along, found again between its two parts as
/// they are placed now: `parts` are the bodies its two picks name, in pick order. The joint of
/// [`find_joints`] between them on the two picked faces, cut to the weld's `stretch` (the gap at
/// the cut ends read along the run's, straight between its ends on planar faces). Where the two
/// faces meet more than once (a wall's edge crossing a hole in the face it stands on), the run the
/// weld's `contact` names. A weld that names none there is refused (None) rather than given one,
/// and so is one whose faces no longer meet in as many runs as it saved: a run gone (or added)
/// would shift the places, so the weld is never moved onto another run. None also when the picks
/// are not two faces in the weld type's group or the parts no longer meet on those faces.
///
/// # Errors
/// The kernel's failure reading a face or an edge.
pub fn joint_of(settings: &WeldSettings, parts: [&Body; 2], reach: f64) -> Result<Option<FoundJoint>> {
    let Some((group, kinds)) = joint_group(&settings.weld_type) else {
        return Ok(None);
    };
    let Some([Some(f), Some(g)]) = settings.picks.get(group).and_then(|p| match p.as_slice() {
        [a, b] if a.face.is_some() && b.face.is_some() => Some([a.index, b.index]),
        _ => None,
    }) else {
        return Ok(None);
    };
    let picked = [PartFace { part: 0, face: f }, PartFace { part: 1, face: g }];
    let runs: Vec<FoundJoint> = find_joints(parts, reach)?
        .into_iter()
        .filter(|j| j.arc.is_none() && kinds.contains(&j.kind) && (j.faces == picked || j.faces == [picked[1], picked[0]]))
        .collect();
    let found = match (runs.len(), settings.contact) {
        (1, None) => runs.into_iter().next(),
        (n, Some([i, of])) if n == of => runs.into_iter().nth(i),
        _ => None,
    };
    let Some(mut joint) = found else {
        return Ok(None);
    };
    if let Some(stretch) = settings.stretch {
        joint = cut(&joint, stretch);
    }
    Ok(Some(joint))
}

/// `joint` cut to the stretch `[s, e]` of its path (fractions from its first end), the gap at the
/// cut ends read along the run's.
pub fn cut(joint: &FoundJoint, stretch: [f64; 2]) -> FoundJoint {
    let (path, gap) = run::cut(joint.path, joint.gap, stretch);
    FoundJoint { path, gap, ..joint.clone() }
}

/// A point of face `face` of `part` across from the middle of `joint`'s run, inside the face's
/// bounds: the middle dropped onto the face's surface (across the gap of an inside corner), or,
/// where the face stops short of it (the far face of a flush joint across its gap), the point the
/// gap to either side of the run across it, dropped likewise. The kernel drops each point and
/// decides it lies on the face as bounded ([`Body::point_lies_on_face`], exact); None when no such
/// point does, or the kernel fails.
fn point_beside(part: &Body, face: usize, joint: &FoundJoint, tol: f64) -> Option<[f64; 3]> {
    let (tries, off) = run::beside(joint.path, joint.gap, joint.air);
    let reach = off + tol;
    tries.into_iter().find_map(|p| {
        let dropped = part.point_lies_on_face(face, Vec3::from(p), reach).ok()??;
        part.point_lies_on_face(face, dropped, tol).ok()?.map(Into::into)
    })
}

/// How far into its own face an inside corner's pick is set off the corner's line (mm): clear of
/// the other part's faces at the weld builder's reach (0.05 mm), within the narrowest face a leg
/// lands on.
const PICK_INSET: f64 = 0.5;

/// The parts of a joint's run, as fractions of it, beside whose middles a face's pick is looked for
/// in turn: the whole run, its halves, its quarters.
const PICK_STRETCHES: [[f64; 2]; 7] = [[0.0, 1.0], [0.0, 0.5], [0.5, 1.0], [0.0, 0.25], [0.25, 0.5], [0.5, 0.75], [0.75, 1.0]];

/// `p`, a point on the line of inside corner `joint` lying on planar face `face` of `part`, moved
/// [`PICK_INSET`] into that face, across the line toward the corner's air. On the line a point lies
/// on both parts, and the weld builder finds each pick's part from its point alone: both picks on
/// one part named that part's own outside edge (Test_Frame's tube ends sitting flat on a tube).
/// `p` itself for a flush joint or a face that is not planar.
fn into_face(part: &Body, face: usize, p: [f64; 3], joint: &FoundJoint) -> [f64; 3] {
    let Some(plane) = part.planar_face(face).filter(|_| joint.kind == JointKind::InsideCorner) else {
        return p;
    };
    let unit = |v: [f64; 3]| {
        let l = dot(v, v).sqrt();
        (l.is_finite() && l > 1e-9).then(|| v.map(|c| c / l))
    };
    let (x, y): ([f64; 3], [f64; 3]) = (plane.x.into(), plane.y.into());
    let [a, b] = joint.path;
    let (Some(n), Some(e)) =
        (unit([x[1] * y[2] - x[2] * y[1], x[2] * y[0] - x[0] * y[2], x[0] * y[1] - x[1] * y[0]]), unit([0, 1, 2].map(|k| b[k] - a[k])))
    else {
        return p;
    };
    // the air in the face's plane, square to the line: from the line into the face
    let (along_n, along_e) = (dot(joint.air, n), dot(joint.air, e));
    let Some(d) = unit([0, 1, 2].map(|k| joint.air[k] - along_n * n[k] - along_e * e[k])) else {
        return p;
    };
    [0, 1, 2].map(|k| p[k] + PICK_INSET * d[k])
}

/// Whether the middle of the bead `picked`'s corner would hold lies inside either part: a
/// right-angled fillet's centroid, `leg`·√2/3 from the corner's line along its air. A small
/// overlap (a plate modelled 0.3 mm into its base) leaves that point in the open; an edge buried
/// a wall deep does not. A point the kernel cannot classify counts as open: the build decides.
fn in_a_part(picked: &PickedJoint, parts: &[&Body], middle: [f64; 3], leg: Option<f64>) -> bool {
    // shortcut: a weld with no leg (a tack) looks 1 mm in; use the tack's own size if tacks on
    // buried edges between 1 mm and a wall deep turn up
    let depth = leg.map_or(1.0, |leg| leg * std::f64::consts::SQRT_2 / 3.0);
    let at = [0, 1, 2].map(|k| middle[k] + depth * picked.joint.air[k]);
    picked.parts.iter().filter_map(|&p| parts.get(p)).any(|part| matches!(part.classify_point(at.into()), Ok(solidcraft_kernel::PointClass::Inside)))
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Whether two faces, each a body and its face, meet in a corner a fillet can lie in: on one body they share
/// an edge, on two they make an inside corner no farther apart than [`DEFAULT_REACH_MM`]. False where the
/// kernel cannot say.
pub fn faces_in_corner([(a, f), (b, g)]: [(&Body, usize); 2]) -> bool {
    if a.same(b) {
        return a.edge_faces_and_points().iter().any(|(faces, _)| faces.contains(&(f as u32)) && faces.contains(&(g as u32)));
    }
    let named = |j: &FoundJoint| {
        let on = j.faces.map(|p| (p.part, p.face));
        j.kind == JointKind::InsideCorner && (on == [(0, f), (1, g)] || on == [(1, g), (0, f)])
    };
    find_joints([a, b], DEFAULT_REACH_MM).is_ok_and(|joints| joints.iter().any(named))
}

/// The joints between `parts[0]` and `parts[1]`, as placed, no farther apart than `reach` mm.
/// Inside corners first (part 0's edges, then part 1's), then flush joints, then flush joints
/// round a bend (with their [`FoundJoint::arc`]). A corner found along an edge of each part (two
/// plates edge to edge) is given once, from part 0's edge. An inside corner's run is cut where the
/// parts close its space within `reach` of its faces. A mesh part, or a `reach` that is not finite
/// and at least 0, has none.
///
/// # Errors
/// The kernel's failure reading a face or an edge.
pub fn find_joints(parts: [&Body; 2], reach: f64) -> Result<Vec<FoundJoint>> {
    find_sunk_joints(parts, reach, reach)
}

/// [`find_joints`], with the inside corners where one part stands up to `depth` inside the other as well
/// (W129: an overlap has no upper limit). A gap keeps `reach`, and so does the open space asked for beside
/// a corner.
///
/// # Errors
/// As [`find_joints`].
pub(crate) fn find_sunk_joints(parts: [&Body; 2], reach: f64, depth: f64) -> Result<Vec<FoundJoint>> {
    // (a depth within the reach asks for nothing more)
    let asked = (reach.to_bits(), reach.max(depth).to_bits(), u8::from(depth.is_finite()));
    pair_once(parts, asked, || read_sunk_joints(parts, reach, depth))
}

/// How much further apart (mm) than a contact search reaches two parts' boxes stand before the kernel is not asked:
/// far over every tolerance it tells a point on a face or an edge by.
const BOX_SPARE: f64 = 1.0;

/// Whether no contact within `reach` can lie between `parts`: each is a place on both, no further apart than that,
/// and their exact boxes stand further apart still. The kernel reads every edge and flat face of both to say so.
fn out_of_reach([a, b]: [&Body; 2], reach: f64) -> bool {
    boxes_beyond(a, b, reach + BOX_SPARE)
}

/// [`find_sunk_joints`] read from the parts.
fn read_sunk_joints(parts: [&Body; 2], reach: f64, depth: f64) -> Result<Vec<FoundJoint>> {
    let _span = solidcraft_profile::span("weld", "find_joints");
    let mut found = Vec::new();
    if !(reach.is_finite() && reach >= 0.0 && depth.is_finite()) || parts.iter().any(|p| p.is_mesh()) {
        return Ok(found);
    }
    // The parts' contacts read from part 1's edges first, once a sunk corner asks for them.
    let mut turned = None;
    // The coarser of the two parts' own tolerances.
    let tol = tolerance(&parts);
    let far = reach.max(depth);
    if out_of_reach(parts, far) {
        return Ok(found);
    }
    let mut contacts = parts[0].contacts_with(parts[1], far, tol)?;
    // the corners an opening at the middle of their run hid, after the other corners
    let corners = contacts.iter().take_while(|c| c.kind == ContactKind::InsideCorner).count();
    let hidden = cut_open::corners_cut_open(parts, &contacts, far, tol);
    contacts.splice(corners..corners, hidden);
    if far > reach {
        contacts.retain(|c| c.gap.iter().all(|g| *g <= reach && (*g >= -reach || c.kind == ContactKind::InsideCorner)));
    }
    for c in feet_as_made(parts, contacts, tol) {
        let joint = found_joint(c);
        if joint.kind != JointKind::InsideCorner {
            found.push(joint);
            continue;
        }
        let Some(joint) = corner_as_made(parts, joint, far, tol, &mut turned)? else {
            continue;
        };
        // The contact's faces of an inside corner: the face the edge lies on, then the rising one.
        let on = joint.faces.map(|f| (f.part, f.face));
        for (path, gap) in open_corner(parts, on, joint.path, joint.gap, joint.air, reach, tol)? {
            found.push(FoundJoint { path, gap, ..joint.clone() });
        }
    }
    Ok(without_far_edges(found, tol))
}

/// `contacts` less the inside corners along an edge that only climbs from a foot's end, each of those feet as long as
/// its part comes out of the face beside it ([`run::riser`], W673, W886): the riser of a low notch in a web that leans
/// a little, a corner cut off, the end of a bar lying nearly flat. An end whose foot is not among the contacts (the
/// long underside of such a bar) stays, as the only joint there.
fn feet_as_made(parts: [&Body; 2], contacts: Vec<Contact>, tol: f64) -> Vec<Contact> {
    let mut out: Vec<Option<Contact>> = contacts.iter().copied().map(Some).collect();
    for (i, c) in contacts.iter().enumerate() {
        if c.kind != ContactKind::InsideCorner || !run::climbs(c.run, c.gap) {
            continue;
        }
        let [(on, base), (rising, side)] = c.faces;
        let (Some(on), Some(part)) = (parts.get(on), parts.get(rising)) else {
            continue;
        };
        let Some(spans) = on.planar_face(base).map(|p| -> [[f64; 3]; 2] { [p.x.into(), p.y.into()] }) else {
            continue;
        };
        let edges = part.edge_faces_and_points().into_iter().filter(|(faces, _)| faces.contains(&(side as u32)));
        let outline: Vec<Vec<[f64; 3]>> = edges.map(|(_, points)| points.into_iter().map(Into::into).collect()).collect();
        let Some(riser) = run::riser(c.run, c.gap, spans, &outline, tol) else {
            continue;
        };
        let own: Vec<usize> = (0..contacts.len()).filter(|&k| contacts.get(k).is_some_and(|k| k.kind == c.kind && k.faces == c.faces)).collect();
        let feet: Vec<_> = own.iter().filter_map(|&k| contacts.get(k)).map(|k| (k.run, k.gap)).collect();
        let foot = run::foot_at(&feet, riser.low, tol).and_then(|k| own.get(k)).copied();
        if (foot.is_some() || riser.step)
            && let Some(slot) = out.get_mut(i)
        {
            *slot = None;
        }
        if riser.step {
            continue;
        }
        let Some(Some(foot)) = foot.and_then(|k| out.get_mut(k)) else {
            continue;
        };
        // (never past the edge of the face it lies over)
        if let Some((run, gap, at)) = run::foot_out_of_face((foot.run, foot.gap), (c.run, c.gap), spans, &outline, tol)
            && matches!(on.point_lies_on_face(base, Vec3::from(at), 10.0 * tol), Ok(Some(_)))
        {
            (foot.run, foot.gap) = (run, gap);
        }
    }
    out.into_iter().flatten().collect()
}

/// `found` less the flush joints read between the far edges of two sheets: thinner together than
/// the reach, their outer faces, turned away from each other, read as an overlap as deep as both
/// sheets beside the joint they really have (the same two flush faces, nearer each other). Kept, a
/// weld with a pick on each sheet laid the same bead twice (B23-6, B40-1).
fn without_far_edges(found: Vec<FoundJoint>, tol: f64) -> Vec<FoundJoint> {
    let apart = |j: &FoundJoint| j.gap[0].abs().max(j.gap[1].abs());
    let beside = |j: &FoundJoint, k: &FoundJoint| match (&j.arc, &k.arc) {
        (None, None) => run::in_overlap(j.path, j.gap, j.air, k.path, tol),
        // (round a bend the gap is the same all along)
        (Some(a), Some(b)) => a.centre.iter().zip(&b.centre).all(|(p, q)| (p - q).abs() <= tol) && (a.radius - b.radius).abs() <= tol - j.gap[0],
        _ => false,
    };
    let far = |j: &FoundJoint| {
        j.kind == JointKind::Flush && found.iter().any(|k| k.kind == JointKind::Flush && k.faces == j.faces && apart(k) < apart(j) && beside(j, k))
    };
    let keep: Vec<bool> = found.iter().map(|j| !far(j)).collect();
    found.into_iter().zip(keep).filter_map(|(j, keep)| keep.then_some(j)).collect()
}

/// Inside corner `joint` as the two parts make it, where its edge lies below the face it was found
/// on. The kernel finds a corner by the faces' planes within the reach, so an edge on one side of a
/// thin part is found on the face of its far side as well (two 5 mm bars mitred, a 2 mm lap):
/// - None where the rising part does not come out past that face ([`rises_past`]): nothing stands
///   there, and a bead in that corner has no leg to lie on;
/// - the other part's edge that lies on the rising face, where it has one: the parts touch there (a
///   3 mm sheet against a plate that goes on below it), and nothing is sunk.
///
/// `turned`: the contacts read from part 1's edges first, kept for the next corner (the first two
/// faces found are given once, from part 0's edge).
fn corner_as_made(parts: [&Body; 2], joint: FoundJoint, reach: f64, tol: f64, turned: &mut Option<Vec<Contact>>) -> Result<Option<FoundJoint>> {
    if joint.gap[0].min(joint.gap[1]) >= -tol {
        return Ok(Some(joint));
    }
    if !rises_past(parts, &joint, tol) {
        return Ok(None);
    }
    if joint.edge.0 != 0 {
        return Ok(Some(joint));
    }
    if turned.is_none() {
        *turned = Some(parts[1].contacts_with(parts[0], reach, tol)?);
    }
    let [on, rising] = joint.faces;
    let same = |c: &Contact| c.kind == ContactKind::InsideCorner && c.edge.0 == 0 && c.faces == [(1, rising.face), (0, on.face)];
    let touching = turned.iter().flatten().find(|c| same(c) && c.gap.iter().all(|g| g.abs() <= tol));
    Ok(Some(match touching {
        Some(c) => FoundJoint { faces: [rising, on], edge: (1, c.edge.1), ..found_joint(*c) },
        None => joint,
    }))
}

/// Whether the part rising from sunk inside corner `joint` comes out past the face the corner lies
/// on, anywhere along the run and by more than the flush mark's height ([`MARK_HEIGHT`]: lower than
/// that no bead stands on it). True where the kernel cannot say.
fn rises_past(parts: [&Body; 2], joint: &FoundJoint, tol: f64) -> bool {
    let plane = |f: PartFace| parts.get(f.part).and_then(|b| b.planar_face(f.face)).map(|p| -> [[f64; 3]; 2] { [p.x.into(), p.y.into()] });
    let [on, rising] = joint.faces;
    let (Some(base), Some(side), Some(part)) = (plane(on), plane(rising), parts.get(rising.part)) else {
        return true;
    };
    let Some(above) = run::past_face(joint.path, joint.gap, joint.air, base, side, MARK_HEIGHT, 10.0 * tol) else {
        return true;
    };
    // (a point so near the part's side that it counts as on it is looked at towards the part)
    let Ok(open) = part.open_stretches(above, joint.gap, joint.air.map(|v| -v), tol) else {
        return true;
    };
    !matches!(open.as_slice(), [all] if run::fractions(above, all.run, tol).is_none())
}

/// The joint the kernel's contact `c` is, its bodies 0 and 1 the parts 0 and 1.
fn found_joint(c: Contact) -> FoundJoint {
    let kind = match c.kind {
        ContactKind::InsideCorner => JointKind::InsideCorner,
        ContactKind::Flush => JointKind::Flush,
    };
    FoundJoint { kind, faces: c.faces.map(|(part, face)| PartFace { part, face }), edge: c.edge, path: c.run, arc: c.arc, gap: c.gap, air: c.air }
}

/// The inside corners between `parts` whose edge lies no farther than `reach` mm off the face at either
/// end, whatever stands beside them ([`find_joints`] looks for open space as far off as its reach).
pub(crate) fn corners_within(parts: [&Body; 2], reach: f64) -> Result<Vec<FoundJoint>> {
    if parts.iter().any(|p| p.is_mesh()) || out_of_reach(parts, reach) {
        return Ok(Vec::new());
    }
    pair_once(parts, (reach.to_bits(), 0, 2), || {
        let tol = tolerance(&parts);
        let mut found = parts[0].contacts_with(parts[1], reach, tol)?;
        // (and the ones an opening at the middle of their run hid, as [`find_joints`] has them)
        let hidden = cut_open::corners_cut_open(parts, &found, reach, tol);
        found.extend(hidden);
        Ok(found.into_iter().map(found_joint).filter(|j| j.kind == JointKind::InsideCorner).collect())
    })
}

/// The joints between every two of `parts`, as placed, no farther apart than `reach` mm
/// ([`find_joints`] on each pair, `parts[i]` before `parts[j]` for `i < j`), each run cut where
/// another of `parts` stands on it: where that part takes the space beside the run, the kernel's
/// [`open_stretches_among`], which also gives the gap at each cut end. A run wholly under another
/// part is gone. A mesh part has no joints and cuts none (its faces are not exact).
///
/// # Errors
/// The kernel's failure reading a face or an edge, or classifying a run against a part.
pub fn find_joints_among(parts: &[&Body], reach: f64) -> Result<Vec<PickedJoint>> {
    let mut out = Vec::new();
    for (i, &a) in parts.iter().enumerate() {
        for (j, &b) in parts.iter().enumerate().skip(i + 1) {
            let pair = find_joints([a, b], reach)?;
            if pair.is_empty() {
                continue;
            }
            let tol = tolerance(&[a, b]);
            let others: Vec<&Body> = parts.iter().enumerate().filter(|&(k, _)| k != i && k != j).map(|(_, &p)| p).collect();
            for (n, joint) in pair.iter().enumerate() {
                // A run round a bend is kept whole: not cut by other parts, not counted among the
                // straight runs its faces meet in.
                if joint.arc.is_some() {
                    out.push(PickedJoint { parts: [i, j], joint: joint.clone(), stretch: None, contact: None });
                    continue;
                }
                let same = |k: &FoundJoint| k.arc.is_none() && k.faces == joint.faces;
                let runs = pair.iter().filter(|k| same(k)).count();
                let contact = (runs > 1).then(|| [pair.iter().take(n).filter(|k| same(k)).count(), runs]);
                for open in open_stretches_among(&others, joint.path, joint.gap, joint.air, tol)? {
                    let stretch = run::fractions(joint.path, open.run, tol);
                    out.push(PickedJoint { parts: [i, j], joint: FoundJoint { path: open.run, gap: open.gap, ..joint.clone() }, stretch, contact });
                }
            }
        }
    }
    Ok(out)
}

/// `joints` (from [`find_joints_among`]) joined into connected runs (T347): the flush joints
/// between the same two parts whose runs meet end to end within `tol`, straight and round a
/// bend, as [`run::joined`] gives them: each run as `(joint, reversed)` in order along it. A
/// flange's top edge going round a corner is one run (straight, the bend, straight); an inside
/// corner, and a flush joint that meets no other, is a run of its own.
#[must_use]
pub fn joined_runs(joints: &[PickedJoint], tol: f64) -> Vec<Vec<(usize, bool)>> {
    let mut groups: Vec<([usize; 2], Vec<usize>)> = Vec::new();
    let mut out = Vec::new();
    for (i, j) in joints.iter().enumerate() {
        if j.joint.kind != JointKind::Flush {
            out.push((i, vec![(i, false)]));
            continue;
        }
        match groups.iter_mut().find(|(parts, _)| *parts == j.parts) {
            Some((_, members)) => members.push(i),
            None => groups.push((j.parts, vec![i])),
        }
    }
    for (_, members) in groups {
        let paths: Vec<[[f64; 3]; 2]> = members.iter().filter_map(|&i| joints.get(i)).map(|j| j.joint.path).collect();
        for chain in run::joined(&paths, tol) {
            let chain: Vec<(usize, bool)> = chain.into_iter().filter_map(|(k, rev)| members.get(k).map(|&i| (i, rev))).collect();
            if let Some(first) = chain.iter().map(|&(i, _)| i).min() {
                out.push((first, chain));
            }
        }
    }
    // In the order of each run's lowest joint.
    out.sort_by_key(|(first, _)| *first);
    out.into_iter().map(|(_, chain)| chain).collect()
}

/// The stretches of an inside corner's run `corner` whose space the two parts leave open: the run
/// moved into the corner, `reach` off both faces whatever the corner's angle, the run's `gap` off
/// the face it lies over and the way `air` leans: `on` is that face and the rising face the run
/// lies on, each `(part, face)` ([`run::corner_standoff`]; a rising face that is not flat is not
/// read), cut where
/// either part takes it ([`Body::open_stretches`]), then moved back as far. A corner the parts
/// close within `reach` of its faces, such as a tab's edge in the clearance of the slot it goes
/// through, is no place for a weld. All of the run when `reach` is no more than `tol` (nothing to
/// look past), or the corner has no angle to look into. An overlap is kept: the weld judges it.
fn open_corner(
    parts: [&Body; 2],
    on: [(usize, usize); 2],
    corner: [[f64; 3]; 2],
    gap: [f64; 2],
    air: [f64; 3],
    reach: f64,
    tol: f64,
) -> Result<Vec<([[f64; 3]; 2], [f64; 2])>> {
    let plane =
        |(part, face): (usize, usize)| parts.get(part).and_then(|b| b.planar_face(face)).map(|p| -> [[f64; 3]; 2] { [p.x.into(), p.y.into()] });
    let by = plane(on[0]).and_then(|base| run::corner_standoff(air, base, plane(on[1]), gap, reach));
    let Some(by) = by.filter(|_| reach > tol) else {
        return Ok(vec![(corner, gap)]);
    };
    let mut pieces = vec![(run::off_corner(corner, air, by, false), gap)];
    for part in parts {
        let mut kept = Vec::new();
        for (path, gap) in pieces {
            for open in part.open_stretches(path, gap, air, tol)? {
                kept.push((open.run, open.gap));
            }
        }
        pieces = kept;
    }
    Ok(pieces.into_iter().map(|(path, gap)| (run::off_corner(path, air, by, true), gap)).collect())
}

/// The tolerance points are tested at: the coarsest of the parts' own.
fn tolerance(parts: &[&Body]) -> f64 {
    parts.iter().map(|p| p.planar_edges_tolerance()).fold(0.0, f64::max)
}

#[cfg(test)]
#[path = "weld_joints_tests.rs"]
mod tests;
