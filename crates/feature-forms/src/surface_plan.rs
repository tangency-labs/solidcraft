//! The part of a Form's displayed surface that stays while only its points move.
use super::{BTreeMap, Cage, Net, Result, SurfacePreview, Topology, Vec3, bad, check_coordinates, key, scx_values};
use solidcraft_geom::form_services::form_subdivision::{StepEdge, step_points, vertex_normals};
use solidcraft_geom::{Mesh, MeshIndex};

/// One subdivision step, but for the points it starts from.
struct Step {
    faces: Vec<Vec<usize>>,
    edges: Vec<StepEdge>,
    incident: Vec<Vec<usize>>,
    corners: Vec<f64>,
}

/// How a cage's displayed surface is connected. It holds for every cage that differs only in where
/// its points are, so a drag makes it once and evaluates the points alone for each move.
pub struct SurfacePlan {
    levels: usize,
    points: usize,
    /// The cage it was made for, without its points.
    source: Cage,
    steps: Vec<Step>,
    /// The displayed net, without its points.
    finest: Cage,
    /// How `finest` is connected; none for a net with faces that are not quads.
    topology: Option<Topology>,
    /// Each cage edge with the points along it on the displayed surface.
    paths: Vec<([usize; 2], Vec<usize>)>,
    /// The displayed mesh, without positions and normals.
    mesh: Mesh,
}

fn without_points(cage: &Cage) -> Cage {
    Cage { points: Vec::new(), faces: cage.faces.clone(), edge_creases: cage.edge_creases.clone(), vertex_creases: cage.vertex_creases.clone() }
}

impl SurfacePlan {
    /// # Errors
    /// Refuses a cage that cannot be shown at this many levels.
    pub fn new(cage: &Cage, levels: usize) -> Result<Self> {
        // Validate the growth budget before carrying any per-edge ancestry forward.
        cage.refined_budget(levels)?;
        let mut finest = without_points(cage);
        let mut count = cage.points.len();
        let mut topology = cage.net().topology()?;
        let mut roots: Vec<usize> = (0..cage.faces.len()).collect();
        let mut paths: Vec<_> = topology.edges.iter().map(|e| ([e.a, e.b], vec![e.a, e.b])).collect();
        let mut steps = Vec::with_capacity(levels);
        for _ in 0..levels {
            for (_, path) in &mut paths {
                *path = finer_path(path, &topology.lookup, count)?;
            }
            roots = finest.faces.iter().zip(&roots).flat_map(|(face, &root)| std::iter::repeat_n(root, face.len())).collect();
            let net = Net { points: count, ..finest.net() };
            let (edges, corners) = net.step_edges(&topology);
            let next = net.refined(&topology)?;
            count += edges.len() + finest.faces.len();
            steps.push(Step { faces: finest.faces, edges, incident: topology.incident, corners });
            finest = next;
            topology = Net { points: count, ..finest.net() }.topology()?;
        }
        let mut mesh = Mesh::default();
        for (face, &root) in finest.faces.iter().zip(&roots) {
            for corner in 1..face.len() - 1 {
                mesh.push_triangle([face[0], face[corner], face[corner + 1]].map(|v| v as u32), root as u32);
            }
        }
        // Only the paths look an edge up.
        topology.lookup = BTreeMap::new();
        let topology = finest.faces.iter().all(|f| f.len() == 4).then_some(topology);
        Ok(Self { levels, points: cage.points.len(), source: without_points(cage), steps, finest, topology, paths, mesh })
    }

    /// Whether this is the plan of `cage` at `levels`, wherever its points are.
    #[must_use]
    pub fn matches(&self, cage: &Cage, levels: usize) -> bool {
        self.levels == levels
            && self.points == cage.points.len()
            && self.source.faces == cage.faces
            && self.source.edge_creases == cage.edge_creases
            && self.source.vertex_creases == cage.vertex_creases
    }

    /// The displayed surface with the cage's points at `points`.
    ///
    /// # Errors
    /// Refuses another number of points than the cage's, and a point that is not finite or too far out.
    pub fn surface(&self, points: &[Vec3]) -> Result<SurfacePreview> {
        if points.len() != self.points {
            return Err(bad("points do not match the cage"));
        }
        let mut at = points.to_vec();
        check_coordinates(&at)?;
        for step in &self.steps {
            at = step_points(&scx_values::points(&at), &step.faces, &step.edges, &step.incident, &step.corners)
                .map(|points| scx_values::from_points(&points))
                .map_err(|e| bad(&e.to_string()))?;
            check_coordinates(&at)?;
        }
        let limit = match &self.topology {
            Some(topology) => Net { points: at.len(), ..self.finest.net() }.limit_vertices(&at, topology)?,
            None => Cage { points: at, ..without_points(&self.finest) }.limit_vertices()?,
        };
        let vertices = limit.get(..self.points).ok_or_else(|| bad("missing evaluated vertices"))?.to_vec();
        let on_surface = |&i: &usize| limit.get(i).copied().ok_or_else(|| bad("missing edge limit point"));
        let boundaries =
            self.paths.iter().map(|(edge, path)| Ok((*edge, path.iter().map(on_surface).collect::<Result<_>>()?))).collect::<Result<_>>()?;
        let mut mesh = Mesh { positions: limit, ..self.mesh.clone() };
        mesh.normals = vertex_normals(&scx_values::points(&mesh.positions), mesh.triangle_indices())
            .map(|normals| normals.into_iter().map(scx_values::from_vector).collect())
            .map_err(|e| bad(&e.to_string()))?;
        let index = MeshIndex::new(&mesh);
        Ok(SurfacePreview { mesh, vertices, boundaries, index })
    }
}

/// The points along `path` one step finer: its own, and the one the step puts on each of its edges.
fn finer_path(path: &[usize], lookup: &BTreeMap<(usize, usize), usize>, points: usize) -> Result<Vec<usize>> {
    let mut next = Vec::with_capacity(path.len() * 2);
    next.extend(path.first());
    for (&a, &b) in path.iter().zip(path.iter().skip(1)) {
        let edge = lookup.get(&key(a, b)).copied().ok_or_else(|| bad("missing descendant edge"))?;
        next.extend([points + edge, b]);
    }
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::Parameters;

    fn bits(points: &[Vec3]) -> Vec<[u64; 3]> {
        points.iter().map(|p| [p.x, p.y, p.z].map(f64::to_bits)).collect()
    }
    /// The displayed surface by its definition: refine the cage, then take each point's limit.
    fn by_definition(cage: &Cage, levels: usize) -> Vec<[u64; 3]> {
        bits(&cage.refined(levels).unwrap().limit_vertices().unwrap())
    }
    fn cages() -> Vec<(&'static str, Cage)> {
        let solid = Parameters { segments: [2, 3, 2], ..Default::default() }.build().unwrap();
        let sheet = Parameters { kind: "plane".into(), segments: [3, 2, 1], ..Default::default() }.build().unwrap();
        let edge = solid.edges().unwrap()[4];
        let mut split = sheet.clone();
        let quad = split.faces.remove(0);
        split.faces.extend([vec![quad[0], quad[1], quad[2]], vec![quad[0], quad[2], quad[3]]]);
        vec![
            ("semi-sharp edge and point", solid.with_creases(&[edge], &[0], 2.5).unwrap()),
            ("sharp edge", solid.with_creases(&[edge], &[], 10.0).unwrap()),
            ("smooth solid", solid),
            ("sheet with triangles", split),
            ("sheet", sheet),
        ]
    }

    #[test]
    fn a_kept_plan_shows_a_moved_cage_bit_for_bit_as_the_cage_itself_is_shown() {
        for (name, cage) in cages() {
            for levels in 0..=2 {
                let plan = SurfacePlan::new(&cage, levels).unwrap();
                let mut moved = cage.clone();
                for (i, p) in moved.points.iter_mut().enumerate() {
                    *p += Vec3::new(0.3 * i as f64, -0.7, 0.11 * (i * i % 7) as f64);
                }
                assert!(plan.matches(&moved, levels), "{name}");
                let (kept, fresh) = (plan.surface(&moved.points).unwrap(), moved.surface(levels).unwrap());
                assert_eq!(bits(&kept.mesh.positions), by_definition(&moved, levels), "{name} at {levels}");
                assert_eq!(bits(&kept.mesh.normals), bits(&fresh.mesh.normals), "{name} at {levels}");
                assert_eq!(kept.mesh.tri_face, fresh.mesh.tri_face, "{name} at {levels}");
                assert_eq!(kept.mesh.triangle_indices(), fresh.mesh.triangle_indices(), "{name} at {levels}");
                assert_eq!(kept.boundaries.len(), cage.edges().unwrap().len(), "{name} at {levels}");
                for (edge, path) in &kept.boundaries {
                    assert_eq!(path.len(), (1 << levels) + 1, "{name} at {levels}");
                    assert_eq!([path[0], path[path.len() - 1]], edge.map(|v| kept.vertices[v]), "{name} at {levels}");
                }
            }
        }
    }

    #[test]
    fn a_plan_is_only_for_the_connections_creases_and_levels_it_was_made_for() {
        let cage = Parameters::default().build().unwrap();
        let plan = SurfacePlan::new(&cage, 1).unwrap();
        assert!(!plan.matches(&cage, 2));
        let edge = cage.edges().unwrap()[0];
        assert!(!plan.matches(&cage.with_creases(&[edge], &[], 3.0).unwrap(), 1));
        assert!(!plan.matches(&cage.with_creases(&[], &[1], 3.0).unwrap(), 1));
        let mut open = cage.clone();
        open.faces.pop();
        assert!(!plan.matches(&open, 1));
        assert!(plan.surface(&cage.points[1..]).is_err());
        let mut far = cage.points.clone();
        for bad in [f64::NAN, 200_000.0] {
            far[0].x = bad;
            assert!(plan.surface(&far).is_err());
        }
    }
}
