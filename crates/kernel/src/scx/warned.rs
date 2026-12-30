//! What scx says of a body it built (`scx_brep::op::Warning`), in words on the feature that asked
//! for it (behaviour decision 175).
//!
//! Every kind scx has is answered here: with words, or as one that is no news to the user
//! ([`quiet`], with why). A kind this build doesn't know (scx's lists are open) is said as such: a
//! warning is never dropped in silence. An operation with typed notes of its own for some kinds
//! ([`crate::FeatureNote`]) names those kinds to [`say`] and says them itself.

use scx_brep::op::{Ended, Mm, NotHonoured, Undrafted, Warning, WarningKind};
use scx_brep::{Entity, FaceId, VertexId};

use crate::Body;
use crate::blend::trimmed_mm;
use crate::failure::location::Site;

/// What a warning says, and the places it names.
#[derive(Default)]
struct Said {
    words: String,
    sites: Vec<Site>,
}

/// Says on the feature what `warnings`, of operation `what` (its name in words, "fillet"), say of its result.
/// `on`: the body the operation took, by whose numbers a face is named. `own`: the kinds the
/// caller says itself, passed over here.
pub(crate) fn say(what: &str, on: Option<&Body>, warnings: &[Warning], own: impl Fn(&WarningKind) -> bool) {
    super::removed_notices(warnings);
    for w in warnings.iter().filter(|w| !quiet(&w.kind) && !own(&w.kind)) {
        let mut said = Said::default();
        said.words = words(what, on, w, &mut said.sites);
        crate::validation::notice_once(said.words, said.sites);
    }
}

/// [`say`] for an operation that says no kind itself.
pub(crate) fn say_all(what: &str, on: Option<&Body>, warnings: &[Warning]) {
    say(what, on, warnings, |_| false);
}

/// Says which faces of `made` the operation `what` could only fit past the model's resolution
/// (`scx_brep::op::Raise`: a long wall whose finer fit is given up, scx PF10227), each with how
/// far off it may be. A raise within the resolution is no news.
pub(crate) fn say_coarser(what: &str, made: &Body, raised: &[scx_brep::op::Raise]) {
    for r in raised {
        let (Entity::Face(_), aimed, off) = (r.entity, r.before.length().mm(), r.after.length().mm()) else { continue };
        if off <= solidcraft_geom::LINEAR_TOL || off <= aimed {
            continue;
        }
        let mut sites = Vec::new();
        let place = face(Some(made), r.entity, &mut sites);
        // The accuracy is said rounded up, so that the wall is as near as said.
        let within = trimmed_mm((off * 1e6).ceil() / 1e6);
        crate::validation::notice_once(
            format!(
                "the {what}: {place} is accurate to {within} mm, not to {} mm as usual, because it is too large for a finer fit",
                trimmed_mm(aimed)
            ),
            sites,
        );
    }
}

/// The kinds that are no news to the user: the body is as asked, to the model's resolution.
fn quiet(kind: &WarningKind) -> bool {
    match kind {
        // What is sampled and not proved: Certify Geometry and the check on request tell it
        // (decision 157).
        WarningKind::Sampled { .. } | WarningKind::Deferred { .. } | WarningKind::Decided { .. }
        // How exactly the body's points and curves meet: the check of the finished body judges it. A face
        // fitted past the resolution is said from the report's raises ([`say_coarser`]).
        | WarningKind::AccuracyRaised | WarningKind::Coincident | WarningKind::AccuracyPastResolution
        // A repair in the record: the solid is the one the file means.
        | WarningKind::ShellReversed
        // Within the resolution, and `FeatureRemoved` beside it says so ([`super::removed_notices`]).
        | WarningKind::LensDropped { .. } | WarningKind::StripDropped { .. } | WarningKind::FeatureRemoved { .. }
        // A chamfer that ends at the far edge of the face its distance is longer than: given only where the
        // user chose to keep that edge (a new chamfer cuts past it), so it is as asked (decision 179).
        | WarningKind::PickNotHonoured { why: NotHonoured::DistanceStopsAtEdge { .. } }
        // A net put on the sphere it is, by less than the resolution.
        | WarningKind::PolesMadePoints { .. } => true,
        // Whether a section crosses itself is searched the same way with Certify Geometry off,
        // where nothing is promised: said only where the user asked for proof.
        WarningKind::SectionNotChecked { .. } => crate::rigor::rigor() != crate::rigor::Rigor::Certified,
        _ => false,
    }
}

/// `p` in words, kept in `sites` as a place.
fn at(p: [Mm; 3], sites: &mut Vec<Site>) -> String {
    // A coordinate that shows as zero is shown without a sign.
    let [x, y, z] = p.map(|v| if v.mm().abs() < 5e-4 { 0.0 } else { v.mm() });
    sites.push(Site::at([x, y, z]));
    format!("({x:.3}, {y:.3}, {z:.3})")
}

/// Vertex `v` of the body taken, in words.
fn corner(on: Option<&Body>, v: VertexId, sites: &mut Vec<Site>) -> String {
    let p = on.and_then(|b| b.scx().ok()).and_then(|b| b.vertex(v)).map(|v| v.point());
    p.map_or_else(|| "a corner".to_string(), |p| at([p.x, p.y, p.z].map(Mm::new), sites))
}

/// The face of the body taken that `entity` is, in words: "face 3", or "a face" where it has no
/// number there.
fn face(on: Option<&Body>, entity: Entity, sites: &mut Vec<Site>) -> String {
    let Entity::Face(f) = entity else { return "a face".to_string() };
    numbered(on, f, sites)
}

fn numbered(on: Option<&Body>, f: FaceId, sites: &mut Vec<Site>) -> String {
    match on.and_then(|b| Some((b, b.face_index(f)?))) {
        Some((b, i)) => {
            sites.push(Site { face: Some(i), body: Some(b.clone()), ..Site::default() });
            format!("face {}", solidcraft_values::numbering::shown(i))
        }
        None => "a face".to_string(),
    }
}

/// The end `v` of the edge `entity` in words ([`corner`]), its site with that edge: the one a warning on a
/// blend's end is shown on.
fn end_place(on: Option<&Body>, entity: Entity, v: VertexId, sites: &mut Vec<Site>) -> String {
    let had = sites.len();
    let place = corner(on, v, sites);
    if let (Entity::Edge(e), Some(b), Some(site)) = (entity, on, sites.get_mut(had))
        && let Some(i) = b.edge_index(e)
    {
        site.edge = Some(i);
        site.body = Some(b.clone());
    }
    place
}

/// The edge of the body taken that `entity` is, in words by its middle, kept in `sites` with the edge.
fn edge_place(on: Option<&Body>, entity: Entity, sites: &mut Vec<Site>) -> String {
    let Entity::Edge(e) = entity else { return "its edge".to_string() };
    let Some((b, p)) = on.and_then(|b| Some((b, scx_bodyq::edge_middle(b.scx().ok()?, e)?))) else { return "its edge".to_string() };
    let place = at([p.x, p.y, p.z].map(Mm::new), sites);
    if let (Some(site), Some(i)) = (sites.last_mut(), b.edge_index(e)) {
        site.edge = Some(i);
        site.body = Some(b.clone());
    }
    format!("the edge at {place}")
}

/// The words of one warning.
fn words(what: &str, on: Option<&Body>, w: &Warning, sites: &mut Vec<Site>) -> String {
    match w.kind {
        WarningKind::LawByParameter { .. } => format!(
            "the {what}'s radius is as set at the ends of its edge, but may change unevenly between them: the edge's length could not be measured"
        ),
        WarningKind::ChamferRanRound { at: p } => {
            format!("the {what} runs on round the part from the ends of the groove and closes on itself at {}", at(p, sites))
        }
        WarningKind::BlendRanPastEnd { end, by } => {
            let by = by.map_or_else(String::new, |by| format!(" by {} mm", trimmed_mm(by.mm())));
            let place = end_place(on, w.entity, end, sites);
            format!("the {what} runs on past the end of its edge at {place}{by}, over the opening, to the wall behind it")
        }
        // The part of the face behind the wall keeps its sharp edge (scx PF11166, D193, decision 216).
        WarningKind::BlendStoppedAtEnd { end, face: f, by } => {
            let place = end_place(on, w.entity, end, sites);
            let goes_on = by.map_or_else(|| "may go on past it".to_string(), |by| format!("goes on {} mm past it", trimmed_mm(by.mm())));
            format!(
                "the {what} stops at the end of its edge at {place}: {} {goes_on} behind the wall there, and that part keeps its sharp edge. If you blend several edges here, the result can depend on their order",
                numbered(on, f, sites)
            )
        }
        WarningKind::RailEndMoved { on: p, .. } => {
            format!("the {what}: a tip thinner than the model's resolution was left out at {}", at(p, sites))
        }
        WarningKind::BlendCutEdge { .. } | WarningKind::BlendCutsUnread => super::ops::blend::cut_edge(what, w.kind),
        WarningKind::CavityGone => format!("the {what}: the hollow is thinner than the model's resolution, so the body stays solid"),
        WarningKind::RoundOpenedAcross => format!("the {what}: the round asked open is open all the way across"),
        WarningKind::PickNotHonoured { why } => not_honoured(what, on, w.entity, why, sites),
        WarningKind::SectionMayCross { section, .. } => format!(
            "section {} of the {what} may cross itself: it comes too close to itself to tell. The {what} is built as if it does not",
            solidcraft_values::numbering::shown(section)
        ),
        WarningKind::SectionNotChecked { section, .. } => format!(
            "whether section {} of the {what} crosses itself could not be checked. The {what} is built as if it does not",
            solidcraft_values::numbering::shown(section)
        ),
        WarningKind::SectionMayStraddleCorner { section } => {
            let section = solidcraft_values::numbering::shown(section);
            format!(
                "section {section} of the {what} may stand across a corner of the guide rail: the {what} runs smoothly through it, so its size beside that section may be wrong. If the rail turns a corner there, place a section where the turn starts and one where it ends"
            )
        }
        WarningKind::CornerNotMitred { corner } => {
            let corner = solidcraft_values::numbering::shown(corner);
            format!(
                "the {what} is not mitred at corner {corner} of its path: its two sides run into each other there, because the bend beside the corner leaves no room for a mitre"
            )
        }
        WarningKind::CornerCutFlat { corner } => {
            let corner = solidcraft_values::numbering::shown(corner);
            format!(
                "the {what} is cut flat at corner {corner} of its path, where an arc beside the corner bends out of its plane: some of the {what} near the inside of the corner may be missing"
            )
        }
        WarningKind::DraftStraightened { tilt } => {
            format!("the {what}: {} leaned by {:.4}° and now stands upright", face(on, w.entity, sites), tilt.rad().to_degrees())
        }
        WarningKind::ProfileClipped { at: p, .. } => {
            format!("the {what}: a profile reaches past the face it is on, and is cut off there at {}", at(p, sites))
        }
        WarningKind::Pinched { at: p } => format!(
            "the result touches itself at a single point, {}: it is built as asked, but what lies on either side of that point is joined there by nothing else",
            at(p, sites)
        ),
        WarningKind::FaceUsedUp { at: p, others, .. } => {
            let more = match others {
                0 => String::new(),
                1 => " and one more face".to_string(),
                n => format!(" and {n} more faces"),
            };
            format!("the {what} left nothing of {}{more}: the body closes without it near {}", face(on, w.entity, sites), at(p, sites))
        }
        WarningKind::EndWentWithBlend { blend } => {
            let end = face(on, w.entity, sites);
            format!("the {what} took {end} away too: it is the flat end of {}, and has no place without it", numbered(on, blend, sites))
        }
        WarningKind::EndedShort { at: p, reached, asked, what: part, .. } => {
            let part = match part {
                Ended::Arm => "a part of the result",
                Ended::Opening => "an opening in the result",
                _ => "the result",
            };
            let reached = reached.map_or_else(String::new, |r| format!(" after {} mm", trimmed_mm(r.mm())));
            format!("the {what}: {part} ends{reached} instead of {} mm, because its walls meet at {}", trimmed_mm(asked.mm()), at(p, sites))
        }
        WarningKind::FinsRemoved { pairs } => {
            let pairs = if pairs == 1 { "a pair".to_string() } else { format!("{pairs} pairs") };
            format!("the {what}: {pairs} of triangles on the same three corners, facing opposite ways, bound nothing and were left out")
        }
        WarningKind::PieceGone { at: p, .. } => format!("the {what} left nothing of a separate piece of the body, near {}", at(p, sites)),
        WarningKind::TouchNotJoined { at: p, proved, .. } => {
            let touch = if proved { "touch" } else { "may touch" };
            format!("the bodies {touch} along a line at {} and are not joined there: make them overlap to join them", at(p, sites))
        }
        WarningKind::LeaveAngleOff { last, by, .. } => {
            let end = if last { "last" } else { "first" };
            format!("the {what}: the angle at the {end} section is approximate, up to {:.4}° off", by.rad().to_degrees())
        }
        WarningKind::LeftStanding { at: p, above, passed, .. } => {
            let place = at(p, sites);
            let stays = numbered(on, passed, sites);
            let (far, side) = (trimmed_mm(above.mm().abs()), if above.mm() < 0.0 { "below" } else { "above" });
            format!("{stays} was not picked and stays: at {place} it now lies {far} mm {side} the moved face. Pick it too to move both")
        }
        WarningKind::BlendLostContact { face: f, up_to } => {
            let named = numbered(on, f, sites);
            // `up_to` is a size as asked: the radius, or the distance, of two the larger. Shown rounded
            // down, so that the size shown does reach.
            let still = up_to.map_or_else(String::new, |m| {
                let size = trimmed_mm((m.mm() * 1e6).floor() / 1e6);
                let of_two = if what == "chamfer" { " (of two distances, the larger)" } else { "" };
                format!(". It still does up to {size} mm{of_two}")
            });
            format!("the {what} no longer reaches {named} beside its edge{still}")
        }
        WarningKind::BlendContactsUnread => {
            let place = edge_place(on, w.entity, sites);
            format!("could not check whether the {what} still reaches both faces beside {place}")
        }
        // The edge is one of the finished body, whose numbers aren't at hand here.
        WarningKind::LineContactKept => "two parts of the body touch each other along a line. The shape is as asked, but a later feature may refuse that line: move the cut a little to avoid it".to_string(),
        // `largest` is rounded down, so that the wall shown is whole.
        WarningKind::ThinBesideOpening { thinnest, largest } => {
            let place = face(on, w.entity, sites);
            let thin = thinnest.map_or_else(|| "thinner than asked".to_string(), |t| format!("only {} mm thick", trimmed_mm(t.mm())));
            let whole = trimmed_mm((largest.mm() * 1e6).floor() / 1e6);
            format!("the {what}: the wall beside {place}, next to the opening, is {thin}. A wall up to {whole} mm keeps its full thickness there")
        }
        WarningKind::StepFootKeptItsPlace { needs, has } => {
            let place = edge_place(on, w.entity, sites);
            format!(
                "the {what}: the flat below the step at {place} is {} mm wide and the round there needs {} mm, so that round kept its place and the one on the step's top moved to meet it",
                trimmed_mm(has.mm()),
                trimmed_mm(needs.mm())
            )
        }
        // An end that has no choice beside one that has is not named (decision 206).
        WarningKind::RunOnChangedNothing => {
            let place = edge_place(on, w.entity, sites);
            format!("the {what}: Run On changed nothing at {place}: there is no end of the picked edges that it can run on past, so the shape is the same without it")
        }
        // The rib of a sheet lower than the wall on the floor it stands on (scx PF7243): the solid is right.
        WarningKind::PartInsideWall { reach } => format!(
            "the {what}: {} of the sheet lies wholly inside the wall made on the faces beside it, {} mm to that side, so nothing of it stands out",
            face(on, w.entity, sites),
            trimmed_mm(reach.mm())
        ),
        // The body is as asked; the moved face could as well have stopped flush (scx PF10599, D188).
        WarningKind::EndRunsOn { beside } => {
            let moved = face(on, w.entity, sites);
            format!(
                "the {what}: {moved} goes on past the end of {} beside it instead of stopping flush there: check that the lip or cut this makes is what you want",
                numbered(on, beside, sites)
            )
        }
        WarningKind::EndRunsOnUnread => format!(
            "could not check whether the {what} takes {} on past the end of a face beside it: look at its ends",
            face(on, w.entity, sites)
        ),
        // A turn saved before the choice between the two (scx PF11756, decision 248).
        WarningKind::CutIntoPlate { plate } => format!(
            "the {what}: {} now goes below {}, the face its block stands on, and cuts into it",
            face(on, w.entity, sites),
            numbered(on, plate, sites)
        ),
        // Read, not bounded: the angle is at least this, and no warning is no promise (scx PF11841).
        WarningKind::PatchCreased { angle } => format!(
            "the {what} has a crease of at least {:.1}° between its own faces, along {}",
            angle.rad().to_degrees().max(0.1),
            edge_place(on, w.entity, sites)
        ),
        // The quiet ones, and what a later scx adds.
        other => {
            let name = format!("{other:?}");
            let name = name.split([' ', '{', '(']).next().unwrap_or_default();
            log::warn!("{what}: no words for the kernel's warning {other:?} on {:?}", w.entity);
            format!("the {what} was built, but the kernel warns of something this version has no words for ({name}): check the result")
        }
    }
}

/// The words of a pick the operation built without ([`WarningKind::PickNotHonoured`]); the
/// blend's own are in [`super::ops::blend::unhonoured`].
fn not_honoured(what: &str, on: Option<&Body>, entity: Entity, why: NotHonoured, sites: &mut Vec<Site>) -> String {
    let unused = |place: String, cause: &str| format!("the {what}: the setback at {place} {cause}, so it was not used");
    match why {
        NotHonoured::SetbackAtJoin { vertex } => {
            unused(corner(on, vertex, sites), "is where one round runs on into the next, with no corner to set back")
        }
        NotHonoured::SetbackAtBridge { vertex } => {
            unused(corner(on, vertex, sites), "is where the round runs over an arc tighter than itself, with no corner to set back")
        }
        NotHonoured::SetbackAtSweptTurn { vertex } => {
            unused(corner(on, vertex, sites), "is where the rounds turn about the sharp edge, with no corner to set back")
        }
        NotHonoured::EndFollowsFace { vertex } => format!(
            "the {what} ends at {} on the face there carried on, not straight on from it: the slope of that face changes along the wall",
            corner(on, vertex, sites)
        ),
        NotHonoured::EndNotVerified { vertex } => format!(
            "the {what} at {}: whether it ends straight on from the face there, or on that face carried on, could not be checked",
            corner(on, vertex, sites)
        ),
        NotHonoured::RoundsNotOnChamfer => {
            let place = match entity {
                Entity::Vertex(v) => corner(on, v, sites),
                _ => "a corner".to_string(),
            };
            format!("the {what}: at {place}, where rounds and chamfers meet, one curved patch closes the corner, and its shape is approximate")
        }
        NotHonoured::NotDrafted { why } => {
            let because = match why {
                Undrafted::NotPlaneOrCone => "it is a ball or a ring face, which cannot be drafted",
                Undrafted::PlaneAcrossPull => "it lies across the pull direction",
                Undrafted::PlaneParallelToNeutral => "it does not meet the neutral plane",
                Undrafted::HingeAlongPull => "it meets the neutral plane along the pull direction",
                Undrafted::AngleTooSteep => "the angle is too steep for it",
                Undrafted::AxisNotAlongPull => "its axis is not along the pull direction",
                Undrafted::NeutralPlanePastApex => "the neutral plane lies past its tip",
                Undrafted::ConeCloses => "the angle would open it flat",
                Undrafted::WallFolds => "it would fold over itself at that angle",
                _ => "it cannot take that angle",
            };
            format!("the {what}: {} was not drafted, because {because}", face(on, entity, sites))
        }
        NotHonoured::RoundCollapses => {
            format!("the {what}: {}, a round, would be left with no radius, so it is gone and its edge is sharp", face(on, entity, sites))
        }
        NotHonoured::SurfaceUnchanged => {
            format!("the {what}: {} already has the surface asked for, so nothing changed there", face(on, entity, sites))
        }
        NotHonoured::ShellWallsMeet | NotHonoured::ShellCavityGone { .. } => {
            format!("the {what}: {}, asked open, stays closed, because no hollow is left", face(on, entity, sites))
        }
        NotHonoured::ShellSealed | NotHonoured::ShellNotOpened => format!("the {what}: {}, asked open, stays closed", face(on, entity, sites)),
        other => {
            log::warn!("{what}: no words for the pick the kernel did not use, {other:?} on {entity:?}");
            format!("the {what}: a pick was not used")
        }
    }
}

#[cfg(test)]
mod tests {
    use solidcraft_values::Vec3;

    use crate::{Body, BoolOp};

    fn block(a: [f64; 3], b: [f64; 3]) -> Body {
        crate::box_solid(Vec3::new(a[0], a[1], a[2]), Vec3::new(b[0], b[1], b[2])).unwrap()
    }

    /// What the feature says of `f`'s operation, and its body.
    fn said(f: impl FnOnce() -> Body) -> (Body, Vec<String>) {
        let _ = (crate::take_feature_notices(), crate::take_warning_places());
        let body = f();
        (body, crate::take_feature_notices())
    }

    fn volume(b: &Body) -> f64 {
        crate::measure(b).unwrap().volume
    }

    /// A face fitted past the model's resolution is said with its number and how far off it may be;
    /// one raised within the resolution is not.
    #[test]
    fn a_face_fitted_past_the_resolution_is_said() {
        use scx_brep::op::Raise;
        use scx_num::units::{Accuracy, Length};
        let body = block([0.0; 3], [10.0; 3]);
        let entity = scx_brep::Entity::Face(body.scx().unwrap().faces().next().unwrap().id());
        let to = |after: f64| {
            let mm = |x: f64| Accuracy::new(Length::from_mm(x)).unwrap();
            [Raise { entity, before: mm(5e-7), after: mm(after) }]
        };
        let (_, notes) = said(|| {
            super::say_coarser("shell", &body, &to(9e-7));
            body.clone()
        });
        assert!(notes.is_empty(), "{notes:?}");
        let (_, notes) = said(|| {
            super::say_coarser("shell", &body, &to(1.9e-4));
            body.clone()
        });
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(notes[0].starts_with("the shell: face ") && notes[0].contains("is accurate to 0.00019 mm"), "{notes:?}");
    }

    /// Two blocks that overlap are joined without a word.
    #[test]
    fn a_plain_join_says_nothing() {
        let (joined, notes) = said(|| crate::boolean(&block([0.0; 3], [10.0; 3]), &block([5.0; 3], [15.0; 3]), BoolOp::Union).unwrap().unwrap());
        assert!((volume(&joined) - (2000.0 - 125.0)).abs() < 1e-6, "{}", volume(&joined));
        assert!(notes.is_empty(), "{notes:?}");
    }

    /// A block 20 x 10 x 10 with a shelf at height 6 beside it (10 more in x). The block's top moved
    /// down 7, to 3, goes past the shelf, which nobody picked: 20 * 10 * 3 + 10 * 10 * 6 mm3, and the
    /// feature says that the shelf stays, 3 mm above the moved face.
    #[test]
    fn a_shelf_the_moved_top_goes_past_is_said_to_stay() {
        let part = crate::boolean(&block([0.0; 3], [20.0, 10.0, 10.0]), &block([20.0, 0.0, 0.0], [30.0, 10.0, 6.0]), BoolOp::Union).unwrap().unwrap();
        let (moved, notes) = said(|| crate::offset_faces_said(&part, &[Vec3::new(10.0, 5.0, 10.0)], -7.0).unwrap());
        assert!((volume(&moved) - 1200.0).abs() < 1e-6, "{}", volume(&moved));
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(notes[0].contains("was not picked and stays") && notes[0].contains("3 mm above the moved face"), "{notes:?}");
    }

    /// A boss 10 x 10, 5 high, on a plate 40 x 40 x 10, its top pushed down 8: a pocket 3 deep in the
    /// plate, 16000 - 300 mm3. The plate is all round it and stays as meant: nothing is said.
    #[test]
    fn a_boss_pushed_into_its_plate_says_nothing() {
        let part =
            crate::boolean(&block([0.0; 3], [40.0, 40.0, 10.0]), &block([15.0, 15.0, 10.0], [25.0, 25.0, 15.0]), BoolOp::Union).unwrap().unwrap();
        let (moved, notes) = said(|| crate::offset_faces_said(&part, &[Vec3::new(20.0, 20.0, 15.0)], -8.0).unwrap());
        assert!((volume(&moved) - 15700.0).abs() < 1e-6, "{}", volume(&moved));
        assert!(notes.is_empty(), "{notes:?}");
    }
}
