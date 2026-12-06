//! Build editable subdivision cages from a prepared graph of pipe source edges.
//! Source identities are carried unchanged. Geometry and chain orientation come
//! exclusively from the prepared source, including when a caller reorders branches.
use crate::api::Vec3;
use crate::services::form_pipe as ops;
use solidcraft_geom::subdivision::{Cage, MAX_FACES, MAX_POINTS, SubdivisionError, pipe_network::PathEdge};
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

    pub fn new(mut edges: Vec<PathEdge>) -> Result<Self> {
        if edges.is_empty() || edges.len() > ops::MAX_PATHS {
            return Err(bad("a pipe needs 1..128 source edges"));
        }
        let paths: Vec<_> = edges.iter().map(|edge| edge.points.as_slice()).collect();
        let ops::NetworkGeometry { paths, nodes, ends } = ops::prepare_network(&paths).map_err(|error| bad(&error.to_string()))?;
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
    pub fn sample(&self, chain: usize, samples: usize) -> Result<Vec<Vec3>> {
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
        ops::sample(&paths, samples, minimum).map_err(|error| bad(&error.to_string()))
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

struct Branch {
    nodes: [usize; 2],
    closed: bool,
    diameter: f64,
    path: Vec<Vec3>,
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
    /// and endpoint incidence always come from the same immutable graph.
    pub fn build(&self, settings: &[BranchSettings], density: usize) -> Result<BuiltNetwork> {
        if settings.len() != self.chains.len() {
            return Err(bad("pipe settings must cover every source chain exactly once"));
        }
        let mut seen = BTreeSet::new();
        let mut branches = Vec::with_capacity(settings.len());
        for setting in settings {
            let chain = self.chains.get(setting.chain).ok_or_else(|| bad("pipe chain index is outside the path"))?;
            if !seen.insert(setting.chain) {
                return Err(bad("pipe settings repeat a source chain"));
            }
            branches.push(Branch {
                nodes: chain.nodes,
                closed: chain.closed,
                diameter: setting.diameter,
                path: self.sample(setting.chain, setting.samples)?,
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
            chords.iter().map(|branches| ops::clearance(branches).map_err(|error| bad(&error.to_string()))).collect::<Result<Vec<_>>>()?;
        let mut cage = Cage::default();
        let mut ports = BTreeMap::<usize, Vec<ops::JunctionPort>>::new();
        let mut segments = Vec::with_capacity(branches.len());
        for chain in branches {
            let diameter = chain.diameter;
            let radius = diameter * 0.5;
            let path = if chain.closed {
                chain.path
            } else {
                ops::trim(&chain.path, clearance[chain.nodes[0]], clearance[chain.nodes[1]]).map_err(|error| bad(&error.to_string()))?
            };
            let caps = chain.nodes.map(|node| degree[node] == 1);
            let sweep = tube(&path, radius, density, chain.closed, caps)?;
            let offset = cage.points.len();
            let first_face = cage.faces.len();
            cage.points.extend(sweep.cage.points);
            cage.faces.extend(sweep.cage.faces.into_iter().map(|face| face.into_iter().map(|v| v + offset).collect()));
            budget(&cage)?;
            if !chain.closed {
                for end in 0..2 {
                    let node = chain.nodes[end];
                    if degree[node] > 2 {
                        ports.entry(node).or_default().push(ops::JunctionPort {
                            direction: ops::outward_port(sweep.tangents[end], end).map_err(|error| bad(&error.to_string()))?,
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
            attach(&mut cage, nodes[node], &ports, density)?;
            budget(&cage)?;
        }
        cage.validate()?;
        if !cage.boundary_loops()?.is_empty() {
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
/// leave either terminal ring open for a network junction to attach to it.
pub fn swept_path(points: &[Vec3], radius: f64, density: usize, closed: bool, caps: [bool; 2]) -> Result<Cage> {
    Ok(tube(points, radius, density, closed, caps)?.cage)
}

fn tube(points: &[Vec3], radius: f64, density: usize, closed: bool, caps: [bool; 2]) -> Result<Sweep> {
    let sweep = ops::sweep(points, radius, density, closed, caps).map_err(|error| bad(&error.to_string()))?;
    let cage = Cage { points: sweep.cage.points, faces: sweep.cage.faces, ..Default::default() };
    cage.validate()?;
    Ok(Sweep { cage, ends: sweep.ends, tangents: sweep.tangents })
}

fn attach(cage: &mut Cage, center: Vec3, ports: &[ops::JunctionPort], density: usize) -> Result<()> {
    let addition = ops::append_junction(&cage.points, cage.faces.len(), center, ports, density).map_err(|error| bad(&error.to_string()))?;
    cage.points.extend(addition.points);
    cage.faces.extend(addition.faces);
    Ok(())
}
