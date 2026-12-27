//! Resolve persistent segment identities and apply their source-specific overrides.
use crate::kernel::{self, api::Vec3};
use solidcraft_feature_forms::pipe_network as forms_pipe;
use solidcraft_feature_forms::{
    SubdivisionError,
    pipe_network::{BuiltPipe, Chain, PathEdge, PipeSettings, SegmentGeometry},
};
use solidcraft_geom::SliceSort as _;

type Result<T> = std::result::Result<T, SubdivisionError>;
fn bad(message: &str) -> SubdivisionError {
    SubdivisionError(message.into())
}

#[derive(Clone, Debug)]
pub struct Network {
    source: forms_pipe::Network,
    chains: Vec<Chain>,
    /// Source chain index for each segment in persistent-name order.
    order: Vec<usize>,
}

impl Network {
    pub fn edges(&self) -> &[PathEdge] {
        self.source.edges()
    }
    pub fn nodes(&self) -> &[Vec3] {
        self.source.nodes()
    }
    pub fn degree(&self) -> &[usize] {
        self.source.degree()
    }
    pub fn chains(&self) -> &[Chain] {
        &self.chains
    }
    pub fn new(mut edges: Vec<PathEdge>) -> Result<Self> {
        if edges.is_empty()
            || edges.len() > 128
            || edges.iter().any(|e| e.key.is_empty() || e.key.len() > 4096 || e.key.contains('\0') || !(2..=32_768).contains(&e.points.len()))
            || edges.iter().map(|e| e.points.len()).sum::<usize>() > 32_768
            || edges.iter().map(|e| e.key.len()).sum::<usize>() > 65_536
        {
            return Err(bad("a pipe needs 1..128 named source edges and bounded curve samples"));
        }
        edges.sort_by_erased(|a, b| a.key.cmp(&b.key));
        if edges.windows(2).any(|pair| matches!(pair, [first, second] if first.key == second.key)) {
            return Err(bad("pipe source edge identities must be distinct"));
        }

        let source = forms_pipe::Network::new(kernel::pipe_geometry().map_err(|error| bad(&error.to_string()))?, edges)?;
        let mut named = Vec::with_capacity(source.chains().len());
        for (index, chain) in source.chains().iter().enumerate() {
            let mut identities = chain
                .edges
                .iter()
                .map(|&(i, _)| source.edges().get(i).map(|edge| edge.key.as_str()))
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| bad("pipe chain lost a source edge"))?;
            identities.sort_erased();
            let key = identities.iter().map(|id| format!("{}:{id}", id.len())).collect::<Vec<_>>().join("|");
            named.push((index, Chain { key, edges: chain.edges.clone(), nodes: chain.nodes, closed: chain.closed }));
        }
        named.sort_by_erased(|(_, a), (_, b)| a.key.cmp(&b.key));
        let (order, chains) = named.into_iter().unzip();
        Ok(Self { source, chains, order })
    }

    /// Average intervals per source edge; the kernel distributes them by arc length.
    pub fn sample(&self, chain: usize, samples: usize) -> Result<Vec<Vec3>> {
        let index = self.order.get(chain).ok_or_else(|| bad("pipe chain index is outside the path"))?;
        self.source.sample(kernel::pipe_geometry().map_err(|error| bad(&error.to_string()))?, *index, samples)
    }

    pub fn build(&self, settings: &PipeSettings) -> Result<BuiltPipe> {
        settings.validate()?;
        let parameters: Vec<_> = self
            .chains
            .iter()
            .zip(&self.order)
            .map(|(chain, &index)| {
                let given = settings.overrides.get(&chain.key);
                forms_pipe::BranchSettings {
                    chain: index,
                    diameter: given.and_then(|v| v.diameter).unwrap_or(settings.diameter),
                    samples: given.and_then(|v| v.samples).unwrap_or(settings.path_samples),
                }
            })
            .collect();
        let geometry = kernel::pipe_geometry().map_err(|error| bad(&error.to_string()))?;
        let built = self.source.build(geometry, &parameters, settings.section_density, [settings.start, settings.end])?;
        let segments = self
            .chains
            .iter()
            .zip(parameters)
            .zip(built.segments)
            .map(|((chain, parameters), segment)| SegmentGeometry {
                key: chain.key.clone(),
                diameter: parameters.diameter,
                samples: parameters.samples,
                path: segment.path,
                faces: segment.faces.collect(),
                closed: chain.closed,
            })
            .collect();
        Ok(BuiltPipe { cage: built.cage, segments })
    }
}
