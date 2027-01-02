//! What scx's warnings say, and where.

use scx_brep::op::{
    ChamferSize, Ended, LawUnmapped, LeftAtEnd, LeftUnderRise, LoftFault, MarginFold, Mm, NoFlatCorner, NotHonoured, Rad, Removal, Undrafted,
    Warning, WarningKind,
};
use scx_brep::{EdgeId, Entity, FaceId, VertexId};
use scx_num::cert::Owed;

use super::*;

/// The first three faces, edges and corners of the box, and the corners' places.
struct Parts {
    faces: [FaceId; 3],
    edges: [EdgeId; 3],
    corners: [VertexId; 3],
    places: [Vec3; 3],
}

fn parts(body: &ScxBody) -> Parts {
    fn three<T: std::fmt::Debug>(all: impl Iterator<Item = T>) -> [T; 3] {
        all.take(3).collect::<Vec<_>>().try_into().unwrap()
    }
    let b = body.brep();
    Parts {
        faces: three(b.faces().map(|f| f.id())),
        edges: three(b.edges().map(|e| e.id())),
        corners: three(b.vertices().map(|v| v.id())),
        places: three(b.vertices().map(|v| v.point()).map(|p| v(p.x, p.y, p.z))),
    }
}

/// What a chamfer of the box that gave the box again would say of `kind`.
fn said(body: &ScxBody, entity: Entity, kind: WarningKind) -> Vec<Note> {
    warned::notes("chamfer", &[Warning { entity, kind }], body.brep(), &[body], |_| None)
}

/// A place in a note's words.
fn at(p: Vec3) -> String {
    format!("({:.3}, {:.3}, {:.3})", p.x, p.y, p.z)
}

/// The kinds of warning that scx 0.11.0 to 0.13.0 added each say what happened, with its size, and name
/// the faces, edges and corners meant on the body they are of.
#[test]
fn a_warning_says_what_happened_and_where() {
    let body = made(BOX);
    let body = ours(&*body);
    let Parts { faces: [f, g, h], edges: [e, e1, e2], corners: [c, c1, _], places: [p, p1, _] } = parts(body);
    let (given, made) = (PlaceOn::Operand(0), PlaceOn::Made);
    let face = |on, id| Place { on, point: None, edge: None, face: Some(id) };
    let point = |p| Place { on: given, point: Some(p), edge: None, face: None };
    let middle = scx_bodyq::edge_middle(body.brep(), e).map(|m| v(m.x, m.y, m.z)).unwrap();
    let edge = Place { on: given, point: Some(middle), edge: Some(0), face: None };
    let inside = v(1.5, -0.00001, 2.25);
    let mm = Mm::new;
    let (on_edge, on_face) = (Entity::Edge(e), Entity::Face(f));
    let cases: Vec<(Entity, WarningKind, Vec<String>, Vec<Place>)> = vec![
        (
            on_edge,
            WarningKind::BlendLeftLand { between: [e1, e2], square: [true, false], length: mm(1.25) },
            vec![format!("the chamfer of the edge at {}", at(middle)), "a sharp edge 1.25 mm long".into()],
            vec![edge],
        ),
        (
            on_face,
            WarningKind::RimBallTooLarge { asked: mm(3.0), fits: mm(2.123_456_78) },
            vec!["radius 3 mm".into(), "up to 2.123456 mm".into()],
            vec![face(made, 0)],
        ),
        (on_face, WarningKind::RimBallTooLarge { asked: mm(3.0), fits: mm(0.0) }, vec!["No radius does".into()], vec![face(made, 0)]),
        (on_face, WarningKind::HollowOnWall { wall: g }, vec!["touches the wall it lies in".into()], vec![face(made, 0), face(made, 1)]),
        (
            on_face,
            WarningKind::PartOfFaceGone { at: [inside.x, inside.y, inside.z].map(mm), after: Some(mm(0.5)), by: g },
            vec!["near (1.500, 0.000, 2.250)".into(), "less than 0.5 mm".into()],
            vec![point(inside), face(given, 0), face(given, 1)],
        ),
        (on_face, WarningKind::EndNotDecided, vec!["couldn't be told".into()], vec![face(given, 0)]),
        (
            on_face,
            WarningKind::StoppedAtEnd { beside: g, past: h, left: LeftAtEnd::Stock },
            vec!["left standing".into()],
            vec![face(given, 0), face(given, 1), face(given, 2)],
        ),
        (
            on_face,
            WarningKind::StoppedAtEnd { beside: g, past: h, left: LeftAtEnd::Gap },
            vec!["the gap beyond that end stays open".into()],
            vec![face(given, 0), face(given, 1), face(given, 2)],
        ),
        (
            on_edge,
            WarningKind::PickNotHonoured { why: NotHonoured::EndPlaneDropped { vertex: c, joint: c1, by: mm(0.25) } },
            vec![format!("ends flat at {}", at(p)), format!("the corner at {}", at(p1)), "up to 0.25 mm".into()],
            vec![edge, point(p), point(p1)],
        ),
    ];
    for (entity, kind, says, places) in cases {
        let notes = said(body, entity, kind);
        let [note] = notes.as_slice() else { panic!("{kind:?}: {notes:?}") };
        assert!(says.iter().all(|s| note.text.contains(s)), "{kind:?}: {}", note.text);
        assert_eq!(note.at, places, "{kind:?}");
    }
}

/// Every kind of warning scx 0.13.0 has, and every reason for a pick it doesn't use.
fn every_kind(Parts { faces: [f, g, _], edges: [e, e1, _], corners: [c, c1, _], .. }: Parts) -> Vec<WarningKind> {
    let (mm, rad, at) = (Mm::new(1.0), Rad::new(0.1), [Mm::new(1.0); 3]);
    let owed = Owed::ScxRetry;
    let size = ChamferSize::Distances { first: mm, second: mm };
    let reasons = [
        NotHonoured::SetbackOffItsEdge { vertex: c },
        NotHonoured::SetbackAtRoundEnd { vertex: c },
        NotHonoured::SetbackOnEdgeNotBlended { vertex: None },
        NotHonoured::SurfaceUnchanged,
        NotHonoured::ShellWallsMeet,
        NotHonoured::ShellSealed,
        NotHonoured::ShellNotOpened,
        NotHonoured::ShellCavityGone { face: f },
        NotHonoured::TakenByRound { by: None },
        NotHonoured::RoundCollapses,
        NotHonoured::EdgeRolledPast,
        NotHonoured::EndFollowsFace { vertex: c },
        NotHonoured::EndPlaneDropped { vertex: c, joint: c1, by: mm },
        NotHonoured::EndNotVerified { vertex: c },
        NotHonoured::EndChoiceNotTold { vertex: c },
        NotHonoured::DistanceStopsAtEdge { edge: e },
        NotHonoured::SetbackAtJoin { vertex: c },
        NotHonoured::SetbackAtBridge { vertex: c },
        NotHonoured::SetbackAtSweptTurn { vertex: c },
        NotHonoured::NotDrafted { why: Undrafted::NotPlaneOrCone },
        NotHonoured::CornerAtLarger { by: e, asked: mm, built: mm },
        NotHonoured::ChamferOnStraightSection { along: f, asked: size, built: size },
        NotHonoured::FlatChamferCorner { why: NoFlatCorner::NoRoom },
        NotHonoured::RoundsNotOnChamfer,
    ];
    let removals = [Removal::Opened, Removal::Closed, Removal::Collapsed, Removal::Rounded];
    let mut all = vec![
        WarningKind::LawByParameter { why: LawUnmapped::NoSpeed },
        WarningKind::ChamferRanRound { at },
        WarningKind::BlendRanPastEnd { end: c, by: None },
        WarningKind::BlendStoppedAtEnd { end: c, face: f, by: None },
        WarningKind::BlendStoppedUnderRise { end: c, face: f, by: None, left: LeftUnderRise::Ledge },
        WarningKind::BlendLeftLand { between: [e, e1], square: [true, true], length: mm },
        WarningKind::RailEndMoved { on: at, by: mm },
        WarningKind::BlendCutEdge { edge: e, at: [at; 2] },
        WarningKind::BlendCutsUnread,
        WarningKind::BlendLostContact { face: f, up_to: None },
        WarningKind::BlendContactsUnread,
        WarningKind::BlendEndUnread { wall: f },
        WarningKind::MarginFolds { why: MarginFold::NotCut },
        WarningKind::PatchCreased { angle: rad },
        WarningKind::AccuracyRaised,
        WarningKind::Coincident,
        WarningKind::AccuracyPastResolution,
        WarningKind::ShellReversed,
        WarningKind::Sampled { owed },
        WarningKind::Deferred { owed },
        WarningKind::Decided { owed },
        WarningKind::LensDropped { kept: e, gone: e1 },
        WarningKind::ChainedLensDropped { kept: e, gone: e1 },
        WarningKind::StripDropped { kept: e, onto: f },
        WarningKind::PolesMadePoints { by: mm, within: mm },
        WarningKind::CavityGone,
        WarningKind::RoundOpenedAcross,
        WarningKind::HollowOnWall { wall: f },
        WarningKind::SectionMayCross { section: 0, segments: [0, 1] },
        WarningKind::SectionMayStraddleCorner { section: 0 },
        WarningKind::LoftWallMayCross { seen: LoftFault::Crosses, at },
        WarningKind::SectionNotChecked { section: 0, segments: [0, 1] },
        WarningKind::CornerNotMitred { corner: 0 },
        WarningKind::CornerCutFlat { corner: 0 },
        WarningKind::DraftStraightened { tilt: rad },
        WarningKind::ProfileClipped { profile: 1, at },
        WarningKind::StartPartLeftOut { inside: true, at },
        WarningKind::Pinched { at },
        WarningKind::LineContactKept,
        WarningKind::FaceUsedUp { at, after: None, clear: None, others: 0 },
        WarningKind::EndedShort { at, reached: None, asked: mm, lost: None, what: Ended::Part },
        WarningKind::FinsRemoved { pairs: 1 },
        WarningKind::PieceGone { at, faces: 6 },
        WarningKind::PartOfFaceGone { at, after: None, by: f },
        WarningKind::TouchNotJoined { at, gap: mm, bound: None, within: mm, proved: true },
        WarningKind::LeaveAngleOff { last: false, by: rad, at },
        WarningKind::TakenToClose { by: f },
        WarningKind::LeftStanding { at, above: mm, passed: f, by: g },
        WarningKind::ThinBesideOpening { thinnest: None, largest: mm },
        WarningKind::ThinBehindPick { at_least: None, asked: mm },
        WarningKind::PartInsideWall { reach: mm },
        WarningKind::StepFootKeptItsPlace { needs: mm, has: mm },
        WarningKind::RimBallTooLarge { asked: mm, fits: mm },
        WarningKind::RunOnChangedNothing,
        WarningKind::EndWentWithBlend { blend: f },
        WarningKind::WebTipUnread { face: f },
        WarningKind::EndRunsOn { beside: f },
        WarningKind::EndRunsOnUnread,
        WarningKind::EndNotDecided,
        WarningKind::StoppedAtEnd { beside: f, past: g, left: LeftAtEnd::Stock },
        WarningKind::CutIntoPlate { plate: f },
        WarningKind::InsideKept,
    ];
    all.extend(reasons.map(|why| WarningKind::PickNotHonoured { why }));
    all.extend(removals.map(|how| WarningKind::FeatureRemoved { how }));
    all
}

/// The warnings an operation has to find words for when it starts to ask scx for what brings them. Until
/// then each is a note with its name, and the body is kept.
const WITHOUT_WORDS: &[&str] = &[
    "LawByParameter",
    "ChamferRanRound",
    "BlendRanPastEnd",
    "BlendStoppedAtEnd",
    "BlendStoppedUnderRise",
    "RailEndMoved",
    "BlendCutEdge",
    "BlendCutsUnread",
    "BlendLostContact",
    "BlendContactsUnread",
    "BlendEndUnread",
    "MarginFolds",
    "PatchCreased",
    "AccuracyPastResolution",
    "ShellReversed",
    "CavityGone",
    "RoundOpenedAcross",
    "SectionMayCross",
    "SectionMayStraddleCorner",
    "LoftWallMayCross",
    "SectionNotChecked",
    "CornerNotMitred",
    "CornerCutFlat",
    "DraftStraightened",
    "ProfileClipped",
    "StartPartLeftOut",
    "FaceUsedUp",
    "EndedShort",
    "FinsRemoved",
    "PieceGone",
    "LeaveAngleOff",
    "TakenToClose",
    "LeftStanding",
    "ThinBesideOpening",
    "ThinBehindPick",
    "PartInsideWall",
    "StepFootKeptItsPlace",
    "RunOnChangedNothing",
    "EndWentWithBlend",
    "WebTipUnread",
    "EndRunsOn",
    "EndRunsOnUnread",
    "CutIntoPlate",
    "InsideKept",
    "SetbackOffItsEdge",
    "SetbackAtRoundEnd",
    "SetbackOnEdgeNotBlended",
    "SurfaceUnchanged",
    "ShellWallsMeet",
    "ShellSealed",
    "ShellNotOpened",
    "ShellCavityGone",
    "TakenByRound",
    "RoundCollapses",
    "EdgeRolledPast",
    "EndFollowsFace",
    "EndNotVerified",
    "EndChoiceNotTold",
    "DistanceStopsAtEdge",
    "SetbackAtJoin",
    "SetbackAtBridge",
    "SetbackAtSweptTurn",
    "NotDrafted",
    "CornerAtLarger",
    "ChamferOnStraightSection",
    "FlatChamferCorner",
    "RoundsNotOnChamfer",
    "FeatureRemoved",
];

/// A warning without words keeps the body and is said by its name; which those are is listed, so that
/// one more, or one less, is seen here.
#[test]
fn a_warning_without_words_is_said_by_its_name() {
    // scx's list is open: nothing else tells that a release added to it.
    assert_eq!(RELEASE, "0.13.0", "look through scx_brep::op's WarningKind and NotHonoured for new ones, and add them to `every_kind`");
    let body = made(BOX);
    let body = ours(&*body);
    let named: Vec<String> = every_kind(parts(body))
        .into_iter()
        .flat_map(|kind| said(body, Entity::Face(parts(body).faces[0]), kind))
        .filter(|note| note.text.contains("no words for"))
        .map(|note| {
            let (_, rest) = note.text.split_once('(').unwrap();
            rest.split_once(')').unwrap().0.to_owned()
        })
        .collect();
    assert_eq!(named, WITHOUT_WORDS);
}
