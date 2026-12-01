//! Source-facet Boolean policy for IFC import. SolidCore orients the operands
//! and computes the difference; an empty result is not a refusal.

use crate::geometry::Mesh;
use crate::mend::outward;
use solidcraft_kernel::services::faceted_exchange::difference::{self, Difference, Refusal};
use solidcraft_kernel::services::faceted_exchange::geometry::Bounds;

/// Maximum triangle count in either operand.
pub const MOST_TRIANGLES: usize = 6_000;
/// Bound the work on generated fragments as well as the size of the operands.
const CORNER_BUDGET: usize = 32_000_000;

/// Broad phase only. The Boolean and shell classification establish actual containment.
pub(crate) fn may_enclose(host: Option<Bounds>, tool: Option<Bounds>) -> bool {
    host.zip(tool).is_some_and(|((lo, hi), (a, b))| (0..3).all(|k| lo[k] < a[k] && b[k] < hi[k]))
}

pub(crate) fn hollow_boundary(mesh: &Mesh) -> Result<Option<Mesh>, String> {
    let boundary = crate::mend::join(std::slice::from_ref(mesh));
    let owners = crate::mend::cavity_owners(&crate::mend::islands(&boundary)).map_err(|why| why.to_string())?;
    Ok(owners.iter().any(Option::is_some).then_some(boundary))
}

/// Can this input be interpreted as a closed operand irrespective of source winding?
pub fn is_solid(mesh: &Mesh) -> bool {
    outward(mesh).is_ok_and(|mesh| mesh.is_closed())
}

/// The remaining source boundary, or the reason this cut could not be made.
pub fn subtract(solid: &Mesh, taken: &Mesh) -> Result<Mesh, Refusal> {
    if solid.triangles().len() > MOST_TRIANGLES || taken.triangles().len() > MOST_TRIANGLES {
        return Err(Refusal::Limit);
    }
    let (a, b) = (outward(solid)?, outward(taken)?);
    match difference::subtract((a.positions(), a.triangles()), (b.positions(), b.triangles()), 1e-5, CORNER_BUDGET)? {
        Difference::Unchanged => Ok(a),
        Difference::Facets { positions, triangles } => {
            let mut mesh = Mesh::new(positions, triangles);
            mesh.weld()?;
            let (positions, mut triangles) = mesh.into_parts();
            difference::remove_slivers(&positions, &mut triangles, 1e-6)?;
            Ok(Mesh::new(positions, triangles))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    type V3 = [f64; 3];
    fn sub(a: V3, b: V3) -> V3 {
        [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
    }

    fn dot(a: V3, b: V3) -> f64 {
        a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
    }

    fn cross(a: V3, b: V3) -> V3 {
        [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
    }

    use crate::geometry::{Extrusion, Placement};

    fn block(low: V3, high: V3) -> Mesh {
        Extrusion {
            profile: vec![[0.0, 0.0], [high[0] - low[0], 0.0], [high[0] - low[0], high[1] - low[1]], [0.0, high[1] - low[1]]],
            holes: Vec::new(),
            analytic_rings: Vec::new(),
            depth_mm: high[2] - low[2],
            direction: [0.0, 0.0, 1.0],
            placement: Placement { origin: low, ..Default::default() },
        }
        .to_mesh()
        .unwrap()
    }

    fn near(got: f64, want: f64) -> bool {
        (got - want).abs() < want.abs() * 1e-9 + 1e-3
    }

    /// The volume a mesh holds, if it holds one: measured from two places
    /// far apart. A surface with a piece missing, or one too many, holds
    /// a different volume from wherever it is looked at.
    fn volume(mesh: &Mesh) -> f64 {
        let from = |origin: V3| -> f64 {
            let held = |t: &[u32; 3]| {
                let [a, b, c] = t.map(|i| sub(mesh.positions()[i as usize], origin));
                dot(a, cross(b, c)) / 6.0
            };
            mesh.triangles().iter().map(held).sum()
        };
        let (here, there) = (from([0.0; 3]), from([-71_234.5, 38_765.4, -12_345.6]));
        assert!((here - there).abs() < here.abs() * 1e-9 + 1.0, "the surface is not closed: {here} from here, {there} from there");
        here
    }

    #[test]
    fn a_hole_through_a_wall_and_a_notch_at_its_foot() {
        let wall = block([0.0, 0.0, 0.0], [4000.0, 200.0, 2700.0]);
        // A window right through, with something to spare on both sides.
        let window = block([1000.0, -50.0, 900.0], [2200.0, 250.0, 2100.0]);
        let left = subtract(&wall, &window).unwrap();
        assert!(near(volume(&left), (4000.0 * 2700.0 - 1200.0 * 1200.0) * 200.0), "{}", volume(&left));
        assert_eq!(left.bounds().unwrap(), ([0.0, 0.0, 0.0], [4000.0, 200.0, 2700.0]));
        // A doorway whose faces lie in the wall's own: its foot, its faces.
        let door = block([2500.0, 0.0, 0.0], [3400.0, 200.0, 2100.0]);
        let both = subtract(&left, &door).unwrap();
        assert!(near(volume(&both), (4000.0 * 2700.0 - 1200.0 * 1200.0 - 900.0 * 2100.0) * 200.0), "{}", volume(&both));
        // One that runs into the window: what both take is taken once.
        let door = block([500.0, 0.0, 0.0], [1400.0, 200.0, 2100.0]);
        let both = subtract(&left, &door).unwrap();
        assert!(near(volume(&both), (4000.0 * 2700.0 - 1200.0 * 1200.0 - 900.0 * 2100.0 + 400.0 * 1200.0) * 200.0), "{}", volume(&both));
        // What lies apart takes nothing; what covers all leaves nothing.
        assert!(near(volume(&subtract(&wall, &block([9000.0, 0.0, 0.0], [9500.0, 200.0, 100.0])).unwrap()), 4000.0 * 200.0 * 2700.0));
        assert!(subtract(&wall, &block([-1.0, -1.0, -1.0], [4001.0, 201.0, 2701.0])).unwrap().is_empty());

        // Bodies as files have them: one inside out, one with every other
        // face turned the wrong way. The same is taken, and the same left.
        let mut inside_out = window.clone();
        inside_out.turn_inside_out();
        let (points, mut triangles) = wall.clone().into_parts();
        triangles.iter_mut().step_by(2).for_each(|t| *t = [t[0], t[2], t[1]]);
        let muddled = Mesh::new(points, triangles);
        let left = subtract(&muddled, &inside_out).unwrap();
        assert!(near(volume(&left), (4000.0 * 2700.0 - 1200.0 * 1200.0) * 200.0), "{}", volume(&left));
    }

    #[test]
    fn a_layer_of_a_wall_is_the_wall_less_its_other_layers() {
        // As some programs write a built-up wall: each layer is the whole
        // wall with every other layer taken away, face lying on face.
        let wall = block([0.0, 0.0, 0.0], [8000.0, 360.0, 3000.0]);
        let layers = [0.0, 15.0, 55.0, 70.0, 220.0, 240.0, 360.0];
        for own in 0..layers.len() - 1 {
            let mut left = wall.clone();
            for other in (0..layers.len() - 1).filter(|k| *k != own) {
                left = subtract(&left, &block([0.0, layers[other], 0.0], [8000.0, layers[other + 1], 3000.0])).unwrap();
            }
            let (low, high) = left.bounds().unwrap();
            assert!(near(low[1], layers[own]) && near(high[1], layers[own + 1]), "layer {own}: from {} to {}", low[1], high[1]);
            assert!(near(volume(&left), 8000.0 * (layers[own + 1] - layers[own]) * 3000.0), "layer {own}: {}", volume(&left));
        }
        // The same far from the origin, where a building's site puts it.
        let far = [-560_000_000.0, -1_120_000_000.0, 250_000.0];
        let at = |p: V3| [p[0] + far[0], p[1] + far[1], p[2] + far[2]];
        let mut left =
            subtract(&block(at([0.0, 0.0, 0.0]), at([8000.0, 360.0, 3000.0])), &block(at([0.0, 0.0, 0.0]), at([8000.0, 240.0, 3000.0]))).unwrap();
        // (Measured back at the origin: out there a volume is the small
        // difference of huge numbers.)
        left.map_positions(|p| [p[0] - far[0], p[1] - far[1], p[2] - far[2]]);
        assert!(near(volume(&left), 8000.0 * 120.0 * 3000.0), "{}", volume(&left));
        let (low, high) = left.bounds().unwrap();
        assert!(near(low[1], 240.0) && near(high[1], 360.0), "{low:?} {high:?}");
    }

    #[test]
    fn a_prism_at_a_slant_is_taken_out_of_a_box() {
        // A roof's slope cuts the top off a wall: a wedge is taken away.
        let wall = block([0.0, 0.0, 0.0], [4000.0, 200.0, 3000.0]);
        let wedge = Extrusion {
            profile: vec![[-100.0, 2000.0], [4100.0, 3100.0], [-100.0, 3100.0]],
            holes: Vec::new(),
            analytic_rings: Vec::new(),
            depth_mm: 400.0,
            direction: [0.0, 0.0, 1.0],
            // Drawn upright in the wall's face, pushed through it.
            placement: Placement { origin: [0.0, 300.0, 0.0], x_axis: [1.0, 0.0, 0.0], z_axis: [0.0, -1.0, 0.0] },
        }
        .to_mesh()
        .unwrap();
        let left = subtract(&wall, &wedge).unwrap();
        // The cut runs from 2026 high at one end to 3000 at x = 3718.
        let slope = 1100.0 / 4200.0;
        let (start, reach) = (2000.0 + 100.0 * slope, (3000.0 - 2000.0) / slope - 100.0);
        let gone = (3000.0 - start) * reach / 2.0 * 200.0;
        assert!(near(volume(&left), 4000.0 * 200.0 * 3000.0 - gone), "{} against {}", volume(&left), 4000.0 * 200.0 * 3000.0 - gone);
    }
}
