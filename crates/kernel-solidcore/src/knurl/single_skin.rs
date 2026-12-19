//! Interior knurling on one periodic stock face. Only the representation seam
//! moves. The two complete circle edges keep their exact stock ancestry.

use cad_geom::v_grooves::patch::{GrooveWindow, interior_seam_turn, interior_windows};
use solidcore_record::brep::{Curve, Frame, Surface};
use solidcraft_kernel_api::{ExactBody, ExactBound, ExactEdge, ExactFace, ExactHistory, ExactUse};

use super::*;

pub(super) fn build(body: &Body, band: &Band, profile: Profile, range: [f64; 2], tolerance: f64) -> Result<(Body, Vec<Option<GrooveFace>>, History)> {
    let [rim] = band.rims[0].edges.as_slice() else { return Err(invalid("single skin requires a complete original rim")) };
    let circle = exact_circle(body, *rim).ok_or_else(|| invalid("the original rim is not circular"))?;
    let turn = interior_seam_turn(profile, &band.frame, circle.start);
    let stock = crate::transform(body, Vec3::ZERO, band.frame.origin, band.frame.normal(), turn)?;
    let mut exact = crate::exact::exact_exported(&stock)?;
    let mut history = exact.history.take().ok_or_else(|| invalid("the representation rotation lost stock ancestry"))?;
    let land = FaceOrigin::Face { operand: 0, face: band.face };
    let wall = history.faces.iter().position(|face| face.origins == [land]).ok_or_else(|| invalid("the stock cylinder lost its ancestry"))?;
    for (i, f) in history.faces.iter_mut().enumerate() {
        f.change = if i == wall { Change::Modified } else { Change::Kept };
    }
    let windows = interior_windows(profile, &band.frame, band.height, range).ok_or_else(|| invalid("cannot plan the periodic groove windows"))?;
    let mut roles = vec![None; exact.body.faces.len()];
    for (index, window) in windows.enumerate() {
        super::check_cancelled()?;
        let role = |side| GrooveFace { count: profile.count(), index: index as u32, side };
        let group = [role(SideOfGroove::FirstFlank), role(SideOfGroove::SecondFlank), role(SideOfGroove::Start), role(SideOfGroove::End)];
        add_window(&mut exact.body, &mut history, wall, band, window, group)?;
        roles.extend(group.map(Some));
    }
    super::check_cancelled()?;
    let (record, map) = crate::exact::assemble(&exact.body)?;
    let mut seen = vec![false; roles.len()];
    if map.faces.len() != roles.len() || !map.faces.iter().all(|&i| seen.get_mut(i).is_some_and(|found| !std::mem::replace(found, true))) {
        return Err(invalid("periodic assembly split or lost a stock or groove face"));
    }
    let history = crate::exact::record_history(&history, &map, &record).ok_or_else(|| invalid("periodic assembly lost exact ancestry"))?;
    let roles = map.faces.iter().map(|&i| roles[i]).collect();
    let result = Body::from_record(record)?;
    check_rims(&result, band, &history, tolerance)?;
    Ok((result, roles, history))
}

fn check_rims(result: &Body, band: &Band, history: &History, tolerance: f64) -> Result<()> {
    for rim in &band.rims {
        let [original] = rim.edges.as_slice() else { return Err(invalid("single skin requires complete original rims")) };
        let source = EdgeOrigin::Edge { operand: 0, edge: *original };
        let mut descendants = history.edges.iter().enumerate().filter(|(_, e)| e.origins.contains(&source));
        let Some((edge, _)) = descendants.next() else { return Err(invalid("periodic assembly lost a stock rim")) };
        let circle = exact_circle(result, edge).ok_or_else(|| invalid("periodic assembly changed a stock circle"))?;
        if descendants.next().is_some()
            || !circle_on(&band.frame, band.radius, tolerance, &circle)
            || (band.frame.height(circle.center) - rim.station).abs() > tolerance
            || !closed_rim(result, &[edge], circle.angle.abs(), band.radius, tolerance)
        {
            return Err(invalid("periodic assembly did not retain one complete edge for a stock rim"));
        }
    }
    Ok(())
}

fn add_window(
    body: &mut ExactBody,
    history: &mut ExactHistory,
    wall: usize,
    band: &Band,
    window: GrooveWindow,
    roles: [GrooveFace; 4],
) -> Result<()> {
    let points = window.vertices.as_flattened();
    let v = body.vertices.len() as u32;
    let e = body.edges.len() as u32;
    body.vertices.extend(points.iter().copied().map(<[f64; 3]>::from));
    let land = FaceOrigin::Face { operand: 0, face: band.face };
    let [first, second, bottom, top] = roles.map(|r| FaceOrigin::Profile { segment: r.segment() });

    // Each edge is shared by the two faces in its construction role.
    let segments = [
        ([0, 1], None, [first, bottom]),
        ([1, 2], None, [second, bottom]),
        ([0, 2], Some(0), [land, bottom]),
        ([3, 4], None, [first, top]),
        ([4, 5], None, [second, top]),
        ([3, 5], Some(1), [land, top]),
        ([0, 3], None, [land, first]),
        ([1, 4], None, [first, second]),
        ([2, 5], None, [land, second]),
    ];
    for ([a, b], mouth, [left, right]) in segments {
        let (curve, interval) = match mouth {
            Some(end) => (
                Curve::Circle {
                    frame: Frame { origin: window.mouth_centres[end].into(), x_axis: band.frame.x.into(), y_axis: band.frame.y.into() },
                    radius: band.radius,
                },
                window.mouth_interval,
            ),
            None => (Curve::Line { start: points[a as usize].into(), end: points[b as usize].into() }, [0.0, 1.0]),
        };
        body.edges.push(ExactEdge { id: body.edges.len() as u64, curve, interval: Some(interval), vertices: [v + a, v + b] });
        history.edges.push(vec![EdgeOrigin::meet(left, right)]);
    }

    let chain = |parts: &[(u32, bool)]| ExactBound::Edges {
        uses: parts.iter().map(|&(edge, forward)| ExactUse { edge: e + edge, forward, pcurve: None }).collect(),
    };
    let wall = body.faces.get_mut(wall).ok_or_else(|| invalid("missing stock cylinder"))?;
    wall.bounds.push(chain(&[(6, true), (5, true), (8, false), (2, false)]));
    let bounds: [&[_]; 4] = [
        &[(0, true), (7, true), (3, false), (6, false)],
        &[(1, true), (8, true), (4, false), (7, false)],
        &[(2, true), (1, false), (0, false)],
        &[(3, true), (4, true), (5, false)],
    ];
    let shell = body.shells.first_mut().ok_or_else(|| invalid("missing stock shell"))?;
    for ((plane, bound), origin) in window.planes.into_iter().zip(bounds).zip([first, second, bottom, top]) {
        let id = body.faces.len();
        body.faces.push(ExactFace {
            id: id as u64,
            surface: Surface::Plane { origin: plane.origin.into(), u_axis: plane.x.into(), v_axis: plane.y.into() },
            forward: true,
            bounds: vec![chain(bound)],
            outer: Some(0),
        });
        shell.push(id as u32);
        history.faces.push(FaceProv { origins: vec![origin], change: Change::Generated });
    }
    Ok(())
}
