//! The weld over a contact area ([`crate::weld_interface`]) from its picks: a face of each of the two
//! parts, any face. The ones that lie against each other are hidden and cannot be clicked, so they
//! are found, again at each build: the weld follows its parts.

use std::collections::{BTreeMap, BTreeSet};

use solidcraft_kernel::{Body, FaceSurface, face_surface};

use super::{BuiltWeld, Result, TOUCH, WeldBuildRefusal, WeldNotice, named, picked};
use crate::weld::WeldSettings;
use crate::weld_interface::{Interface, contacts, interface};

/// The places in `parts` of the two parts picked.
fn two(s: &WeldSettings, parts: &[(&str, &Body)]) -> Result<[usize; 2]> {
    <[usize; 2]>::try_from(named(&[&picked(s, "area", parts)?]))
        .map_err(|_| WeldBuildRefusal::Picks("this weld joins two parts over the whole area where they touch: click one face of each, any face"))
}

pub(super) fn build(s: &WeldSettings, parts: &[(&str, &Body)]) -> Result<BuiltWeld> {
    let _span = solidcraft_profile::span("weld", "interface");
    let [(name, a), (_, b)] = two(s, parts)?.map(|i| parts[i]);
    // (a mesh body and an open surface are no solids to cut the line off at)
    let solid: Vec<&Body> = parts.iter().map(|(_, body)| *body).filter(|body| !body.is_mesh() && !body.is_surface()).collect();
    let built = interface(a, b, &contacts(a, b, TOUCH), &solid)?;
    let notices = told(&built, name, a).into_iter().map(WeldNotice::Curved).collect();
    Ok(BuiltWeld { bodies: built.bodies, notices })
}

/// What the user is told of `built`, whose first part is `a`, called `name`.
fn told(built: &Interface, name: &str, a: &Body) -> Vec<String> {
    let mut told = Vec::new();
    if !built.left_out.is_empty() {
        let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
        for face in built.left_out.iter().map(|[f, _]| *f).collect::<BTreeSet<_>>() {
            let kind = match face_surface(a, face) {
                Some(FaceSurface::Plane { .. }) => "flat".to_owned(),
                Some(FaceSurface::Cylinder { radius, .. } | FaceSurface::Sphere { radius, .. }) => format!("round, radius {radius:.2} mm"),
                Some(FaceSurface::Torus { minor, .. }) => format!("round, radius {minor:.2} mm"),
                Some(FaceSurface::Cone { .. }) => "conical".to_owned(),
                None => "freeform".to_owned(),
            };
            *kinds.entry(kind).or_default() += 1;
        }
        let kinds: Vec<String> = kinds.iter().map(|(kind, n)| format!("{n} {kind}")).collect();
        told.push(format!("Not all of the contact area could be welded. These faces of {name} are left out: {}.", kinds.join("; ")));
    }
    if built.proud {
        told.push("A part is thinner than 0.2 mm at this weld: the weld drawn stands out at its back.".to_owned());
    }
    let unseen = match (built.no_rim.is_some(), built.hidden) {
        (true, true) => "The line round the weld could not be drawn. The area is welded inside the parts: only a section view shows it.",
        (true, false) => {
            "The line round the weld could not be drawn everywhere. Where it is missing the area is still welded: only a section view shows it there."
        }
        (false, true) if !built.proud => {
            "This weld is closed in by its parts all round, so nothing of it shows from outside: only a section view shows it."
        }
        (false, _) => return told,
    };
    told.push(unseen.to_owned());
    told
}

/// The two parts a weld over a contact area joins; `None` for any other weld.
pub(crate) fn parts_in_contact<'a>(s: &WeldSettings, parts: &[(&str, &'a Body)]) -> Option<[&'a Body; 2]> {
    let two = (s.weld_type == "interface").then(|| two(s, parts).ok()).flatten()?;
    Some(two.map(|i| parts[i].1))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::weld::WeldPick;
    use solidcraft_kernel::box_solid;

    /// A post 20 x 20 on a plate, 163.232 mm3 (`weld_interface_tests.rs`), with an open surface that stands across
    /// the line on the post's +x side, 0.1 mm off it: the line is whole and nothing is told.
    #[test]
    fn an_open_surface_beside_a_contact_weld_leaves_its_line_whole() {
        let block = |a: [f64; 3], b: [f64; 3]| box_solid(a.into(), b.into()).unwrap();
        let (plate, post) = (block([-50.0, -50.0, -10.0], [50.0, 50.0, 0.0]), block([-10.0, -10.0, 0.0], [10.0, 10.0, 60.0]));
        let sheet = solidcraft_kernel::copy_faces(&block([10.1, -40.0, -5.0], [30.0, 40.0, 40.0]), &[[10.1, 0.0, 20.0].into()]).unwrap();
        assert!(sheet.is_surface());
        let on = |part: &str| WeldPick {
            point: None,
            edge: None,
            face: Some([0.0; 3]),
            body: Some(part.to_owned()),
            index: Some(0),
            name: None,
            from_edges: None,
            source: None,
        };
        let weld = WeldSettings {
            weld_type: "interface".into(),
            picks: [("area".to_owned(), vec![on("post"), on("plate")])].into_iter().collect(),
            ..Default::default()
        };
        let built = build(&weld, &[("plate", &plate), ("sheet", &sheet), ("post", &post)]).unwrap();
        let volume: f64 = built.bodies.iter().map(|b| b.volume_at(1e-9).unwrap()).sum();
        assert!((volume - 163.232).abs() < 1e-3 && built.notices.is_empty(), "{volume} {:?}", built.notices);
    }

    /// What is left out, a foil's back and a weld that shows nowhere are each told; a whole weld tells nothing.
    #[test]
    fn a_contact_weld_tells_what_is_not_as_asked() {
        let pin = solidcraft_kernel::cylinder([0.0; 3].into(), [0.0, 0.0, 1.0].into(), 0.25, 5.0).unwrap();
        let skin = (0..pin.face_count()).find(|&f| matches!(face_surface(&pin, f), Some(FaceSurface::Cylinder { .. }))).unwrap();
        let whole = || Interface { bodies: Vec::new(), no_rim: None, left_out: Vec::new(), hidden: false, proud: false };
        let said = |built: Interface| told(&built, "Pin", &pin).join(" ");
        assert_eq!(said(whole()), "");
        let text = said(Interface { left_out: vec![[skin, 3], [skin, 4]], ..whole() });
        assert!(text.ends_with("These faces of Pin are left out: 1 round, radius 0.25 mm."), "{text}");
        assert!(said(Interface { proud: true, ..whole() }).contains("stands out at its back"));
        assert!(said(Interface { hidden: true, ..whole() }).contains("nothing of it shows from outside"));
        for hidden in [false, true] {
            let text = said(Interface { no_rim: Some("why".to_owned()), hidden, ..whole() });
            assert!(text.contains("only a section view shows it"), "{text}");
        }
    }
}
