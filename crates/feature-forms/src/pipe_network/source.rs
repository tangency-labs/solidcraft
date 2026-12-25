//! Build editable subdivision cages from a prepared graph of pipe source edges.
//! Source identities are carried unchanged. Geometry and chain orientation come
//! exclusively from the prepared source, including when a caller reorders branches.
use super::{EndShape, PathEdge};
use crate::profile_extrusion::SHARP;
use crate::{Cage, EdgeCrease, MAX_FACES, MAX_POINTS, SubdivisionError, VertexCrease};
use cad_values::Vec3;
use solidcraft_kernel_api::pipe::{JunctionPort, PipeEnd, PipeGeometry, PreparedPaths};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

type Result<T> = std::result::Result<T, SubdivisionError>;
fn bad(message: &str) -> SubdivisionError {
    SubdivisionError(message.into())
}

#[derive(Clone, Debug)]
pub struct SourceChain {
    pub edges: Vec<(usize, bool)>,
    pub nodes: [usize; 2],
    pub closed: bool,
}

#[derive(Clone, Debug)]
pub struct Network {
    edges: Vec<PathEdge>,
    nodes: Vec<Vec3>,
    degree: Vec<usize>,
    chains: Vec<SourceChain>,
}

impl Network {
    pub fn edges(&self) -> &[PathEdge] {
        &self.edges
    }
    pub fn nodes(&self) -> &[Vec3] {
        &self.nodes
    }
    pub fn degree(&self) -> &[usize] {
        &self.degree
    }
    pub fn chains(&self) -> &[SourceChain] {
        &self.chains
    }

    pub fn new(geometry: &dyn PipeGeometry, mut edges: Vec<PathEdge>) -> Result<Self> {
        if edges.is_empty() || edges.len() > 128 {
            return Err(bad("a pipe needs 1..128 source edges"));
        }
        let paths: Vec<_> = edges.iter().map(|edge| edge.points.as_slice()).collect();
        let PreparedPaths { paths, nodes, ends } = geometry.prepare_network(&paths).map_err(|error| bad(&error.to_string()))?;
        if paths.len() != edges.len() || ends.len() != edges.len() || ends.iter().flatten().any(|&node| node >= nodes.len()) {
            return Err(bad("pipe preparation returned inconsistent endpoints"));
        }
        let mut adjacency = BTreeMap::<usize, Vec<usize>>::new();
        for (id, ((edge, points), endpoints)) in edges.iter_mut().zip(paths).zip(&ends).enumerate() {
            edge.points = points;
            for &node in endpoints {
                adjacency.entry(node).or_default().push(id);
            }
        }
        let degree: Vec<_> = (0..nodes.len()).map(|i| adjacency.get(&i).map_or(0, Vec::len)).collect();
        if degree.iter().any(|n| *n > 6) {
            return Err(bad("a pipe junction supports at most six branches"));
        }
        let mut used = BTreeSet::new();
        let mut chains = Vec::new();
        for (start, _) in degree.iter().enumerate().filter(|&(_, &count)| count != 2) {
            for &edge in adjacency.get(&start).into_iter().flatten() {
                if !used.contains(&edge) {
                    chains.push(trace(start, edge, &ends, &adjacency, &mut used)?);
                }
            }
        }
        for (edge, &[start, _]) in ends.iter().enumerate() {
            if !used.contains(&edge) {
                chains.push(trace(start, edge, &ends, &adjacency, &mut used)?);
            }
        }
        Ok(Self { edges, nodes, degree, chains })
    }

    /// `samples` is the average number of intervals per original source edge.
    /// Allocate the total by arc length, retaining at least one on every edge.
    pub fn sample(&self, geometry: &dyn PipeGeometry, chain: usize, samples: usize) -> Result<Vec<Vec3>> {
        let chain = self.chains.get(chain).ok_or_else(|| bad("pipe chain index is outside the path"))?;
        if !(1..=20).contains(&samples) {
            return Err(bad("pipe path samples must be 1..20"));
        }
        let paths = chain
            .edges
            .iter()
            .map(|&(i, forward)| self.edges.get(i).map(|edge| (edge.points.as_slice(), forward)))
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| bad("pipe chain lost a source edge"))?;
        let minimum = if chain.nodes[0] == chain.nodes[1] { 3 } else { 1 };
        geometry.sample(&paths, samples, minimum).map_err(|error| bad(&error.to_string()))
    }

    /// The source curve's own direction where `chain` starts, or stops when `last`.
    fn direction(&self, chain: &SourceChain, last: bool) -> Option<Vec3> {
        let &(edge, forward) = if last { chain.edges.last()? } else { chain.edges.first()? };
        // A chain that runs its curve forwards starts where the curve starts.
        self.edges.get(edge)?.tangents[usize::from(last == forward)]
    }
}

fn trace(
    start: usize,
    mut edge: usize,
    ends: &[[usize; 2]],
    adjacency: &BTreeMap<usize, Vec<usize>>,
    used: &mut BTreeSet<usize>,
) -> Result<SourceChain> {
    let mut node = start;
    let mut path = Vec::new();
    for _ in 0..=ends.len() {
        if !used.insert(edge) {
            return Err(bad("pipe chain repeats a source edge"));
        }
        let pair = ends.get(edge).ok_or_else(|| bad("pipe chain lost an endpoint"))?;
        let forward = pair[0] == node;
        if !forward && pair[1] != node {
            return Err(bad("pipe chain is disconnected"));
        }
        path.push((edge, forward));
        node = pair[usize::from(forward)];
        let incident = adjacency.get(&node).ok_or_else(|| bad("pipe path lost a node"))?;
        if node == start || incident.len() != 2 {
            return Ok(SourceChain { edges: path, nodes: [start, node], closed: node == start && incident.len() == 2 });
        }
        edge = incident.iter().copied().find(|i| !used.contains(i)).ok_or_else(|| bad("pipe chain has no unused continuation"))?;
    }
    Err(bad("pipe chain traversal exceeded its budget"))
}

/// Settings for one of this network's immutable chains.
pub struct BranchSettings {
    pub chain: usize,
    pub diameter: f64,
    pub samples: usize,
}

/// Resolve the complete chain order before sampling or building any geometry.
fn order_chains<'a>(chains: &'a [SourceChain], settings: &[BranchSettings]) -> Result<Vec<&'a SourceChain>> {
    if settings.len() != chains.len() {
        return Err(bad("pipe settings must cover every source chain exactly once"));
    }
    let mut seen = BTreeSet::new();
    settings
        .iter()
        .map(|setting| {
            let chain = chains.get(setting.chain).ok_or_else(|| bad("pipe chain index is outside the path"))?;
            if !seen.insert(setting.chain) {
                return Err(bad("pipe settings repeat a source chain"));
            }
            Ok(chain)
        })
        .collect()
}

struct Branch {
    nodes: [usize; 2],
    closed: bool,
    diameter: f64,
    path: Vec<Vec3>,
    /// The source curve's direction at each end of the chain ([`Network::direction`]).
    directions: [Option<Vec3>; 2],
}

pub struct BranchGeometry {
    pub path: Vec<Vec3>,
    pub faces: Range<usize>,
}

pub struct BuiltNetwork {
    pub cage: Cage,
    /// Generated paths and swept face ranges in requested order.
    pub segments: Vec<BranchGeometry>,
}

impl Network {
    /// Build every prepared chain exactly once, in the supplied order. Paths
    /// and endpoint incidence always come from the same immutable graph. The
    /// free ends are finished as `ends` says: `ends[0]` where a chain starts,
    /// `ends[1]` where it ends. A free end is one that no other chain meets; a
    /// closed chain has none. Only a flat end gets its source curve's direction
    /// ([`PathEdge::tangents`]).
    pub fn build(&self, geometry: &dyn PipeGeometry, settings: &[BranchSettings], density: usize, ends: [EndShape; 2]) -> Result<BuiltNetwork> {
        let chains = order_chains(&self.chains, settings)?;
        let mut branches = Vec::with_capacity(settings.len());
        for (setting, chain) in settings.iter().zip(chains) {
            branches.push(Branch {
                nodes: chain.nodes,
                closed: chain.closed,
                diameter: setting.diameter,
                path: self.sample(geometry, setting.chain, setting.samples)?,
                directions: [false, true].map(|last| self.direction(chain, last)),
            });
        }
        let nodes = &self.nodes;
        let degree = &self.degree;
        let mut chords = vec![Vec::new(); nodes.len()];
        for chain in &branches {
            let path = &chain.path;
            let diameter = chain.diameter;
            if chain.closed {
                continue;
            }
            let start = path.first_chunk::<2>().copied().ok_or_else(|| bad("pipe path needs two stations"))?;
            let &[last_two, last] = path.last_chunk::<2>().ok_or_else(|| bad("pipe path needs two stations"))?;
            for (node, branch) in chain.nodes.into_iter().zip([start, [last, last_two]]) {
                if degree[node] > 2 {
                    chords[node].push((branch, diameter));
                }
            }
        }
        let clearance =
            chords.iter().map(|branches| geometry.clearance(branches).map_err(|error| bad(&error.to_string()))).collect::<Result<Vec<_>>>()?;
        let mut cage = Cage::default();
        let mut ports = BTreeMap::<usize, Vec<JunctionPort>>::new();
        let mut segments = Vec::with_capacity(branches.len());
        // The free ends left open, each an opening of the finished cage.
        let mut openings = 0;
        for chain in branches {
            let diameter = chain.diameter;
            let radius = diameter * 0.5;
            let path = if chain.closed {
                chain.path
            } else {
                geometry.trim(&chain.path, clearance[chain.nodes[0]], clearance[chain.nodes[1]]).map_err(|error| bad(&error.to_string()))?
            };
            let shapes = [0, 1].map(|end| if degree[chain.nodes[end]] == 1 { ends[end] } else { EndShape::Open });
            if !chain.closed {
                openings += shapes.iter().zip(chain.nodes).filter(|&(shape, node)| *shape == EndShape::Open && degree[node] == 1).count();
            }
            // Round and pointed ends stay on the sampled piece: turned to the curve they can miss
            // Finish's fit on the largest pipes.
            let directions = [0, 1].map(|end| chain.directions[end].filter(|_| shapes[end] == EndShape::Flat));
            let sweep = tube(geometry, &path, radius, density, chain.closed, shapes.map(EndShape::kernel), directions)?;
            let offset = cage.points.len();
            let first_face = cage.faces.len();
            cage.points.extend(sweep.cage.points);
            cage.faces.extend(sweep.cage.faces.into_iter().map(|face| face.into_iter().map(|v| v + offset).collect()));
            cage.edge_creases
                .extend(sweep.cage.edge_creases.into_iter().map(|crease| EdgeCrease { edge: crease.edge.map(|v| v + offset), ..crease }));
            cage.vertex_creases.extend(sweep.cage.vertex_creases.into_iter().map(|crease| VertexCrease { vertex: crease.vertex + offset, ..crease }));
            budget(&cage)?;
            if !chain.closed {
                for end in 0..2 {
                    let node = chain.nodes[end];
                    if degree[node] > 2 {
                        ports.entry(node).or_default().push(JunctionPort {
                            direction: geometry.outward_port(sweep.tangents[end], end).map_err(|error| bad(&error.to_string()))?,
                            ring: sweep.ends[end].iter().map(|v| v + offset).collect(),
                            radius,
                            reverse: end == 1,
                        });
                    }
                }
            }
            segments.push(BranchGeometry { path, faces: first_face..cage.faces.len() });
        }
        for (node, ports) in ports {
            if ports.len() != degree[node] {
                return Err(bad("pipe junction lost a branch"));
            }
            attach(geometry, &mut cage, nodes[node], ports, density)?;
            budget(&cage)?;
        }
        cage.validate()?;
        if cage.boundary_loops()?.len() != openings {
            return Err(bad("pipe network did not close every branch"));
        }
        Ok(BuiltNetwork { cage, segments })
    }
}

fn budget(cage: &Cage) -> Result<()> {
    if cage.points.len() > MAX_POINTS || cage.faces.len() > MAX_FACES {
        return Err(bad("pipe control cage exceeds its editing budget"));
    }
    Ok(())
}

struct Sweep {
    cage: Cage,
    ends: [Vec<usize>; 2],
    tangents: [Vec3; 2],
}

/// Sweep a sampled path. A closed path has no terminal caps; an open path may
/// leave either terminal ring open for a network junction to attach to it, and
/// closes the others with soft ends.
pub fn swept_path(geometry: &dyn PipeGeometry, points: &[Vec3], radius: f64, density: usize, closed: bool, caps: [bool; 2]) -> Result<Cage> {
    let ends = caps.map(|cap| if cap { PipeEnd::Soft } else { PipeEnd::Open });
    Ok(tube(geometry, points, radius, density, closed, ends, [None; 2])?.cage)
}

/// How sharp a pointed end's tip stays: sharp for three subdivision levels, then smooth.
///
/// A tip sharp at every level is a true cone point, which Finish's tiled CAD fit only
/// approaches linearly, so its deviation grows with the pipe: at the default 0.05 mm a 40 mm
/// rod of diameter 10 finished at 0.0429 mm, diameter 20 failed at best 0.0789 mm and 40 at
/// 0.158 mm. With 3 the same rods (4 diameters long) finished at 0.0089, 0.0178 and 0.0355 mm,
/// and the surface reaches 0.845 of a radius past the end at one section segment (0.923 at
/// two) instead of the whole radius. 4 reached 0.899 but needed 0.0443 mm at diameter 40;
/// 2 reached 0.764.
const TIP: f64 = 3.0;

/// The swept cage with the kernel's sharp rims as creases that stay sharp at every level and
/// its tips as [`TIP`] creases.
fn tube(
    geometry: &dyn PipeGeometry,
    points: &[Vec3],
    radius: f64,
    density: usize,
    closed: bool,
    ends: [PipeEnd; 2],
    directions: [Option<Vec3>; 2],
) -> Result<Sweep> {
    let sweep = geometry.sweep(points, radius, density, closed, ends, directions).map_err(|error| bad(&error.to_string()))?;
    let cage = Cage {
        points: sweep.cage.points,
        faces: sweep.cage.faces,
        edge_creases: sweep.sharp_edges.into_iter().map(|edge| EdgeCrease { edge, sharpness: SHARP }).collect(),
        vertex_creases: sweep.sharp_points.into_iter().map(|vertex| VertexCrease { vertex, sharpness: TIP }).collect(),
    };
    cage.validate()?;
    Ok(Sweep { cage, ends: sweep.ends, tangents: sweep.tangents })
}

fn attach(geometry: &dyn PipeGeometry, cage: &mut Cage, center: Vec3, ports: Vec<JunctionPort>, density: usize) -> Result<()> {
    let addition = geometry.junction(&cage.points, cage.faces.len(), center, ports, density).map_err(|error| bad(&error.to_string()))?;
    cage.points.extend(addition.points);
    cage.faces.extend(addition.faces);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_pipe_checks_coverage_and_preserves_requested_order_before_geometry() {
        let chains = [
            SourceChain { edges: vec![(0, true)], nodes: [0, 1], closed: false },
            SourceChain { edges: vec![(1, true)], nodes: [2, 3], closed: false },
        ];
        let setting = |chain| BranchSettings { chain, diameter: 2.0, samples: 2 };
        assert!(order_chains(&chains, &[setting(0)]).is_err());
        assert!(order_chains(&chains, &[setting(1), setting(1)]).is_err());
        assert!(order_chains(&chains, &[setting(0), setting(2)]).is_err());
        let ordered = order_chains(&chains, &[setting(1), setting(0)]).unwrap();
        assert_eq!(ordered.iter().map(|chain| chain.nodes).collect::<Vec<_>>(), [[2, 3], [0, 1]]);
    }
}
