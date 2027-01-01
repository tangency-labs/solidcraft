//! Display-only outlines, prepared and classified in bounded batches on native and wasm.
//! Topology is shared by placements and survives camera movement. Large scenes fill in over
//! subsequent frames, within adjacency and output safety caps; authored edges always draw.
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, Weak};

use cad_values::Vec3;
use solidcraft_engine::doc::{Mat, apply_point, apply_vector, mat_inverse};
use solidcraft_engine::geom::Mesh;
use solidcraft_engine::render::{PreparedSilhouettes, SilhouetteBuilder, SilhouetteView};
use solidcraft_viewport::Camera;

pub(crate) const WORK_PER_FRAME: usize = 8_192;
const MAX_ADJACENCY_EDGES: usize = 250_000;
const MAX_CACHED_CANDIDATES: usize = 500_000;
const MAX_CACHED_MESHES: usize = 256;
/// Bounds copying/uploading the view-dependent buffer as well as its allocation.
const MAX_SEGMENTS: usize = 65_536;

pub(crate) struct Source {
    mesh: Arc<Mesh>,
    placement: Mat,
    inverse: Mat,
    /// How much of its lines' opacity is shown.
    shown: f64,
}

impl Source {
    pub fn new(mesh: Arc<Mesh>, placement: Mat) -> Option<Self> {
        Some(Self { mesh, inverse: mat_inverse(&placement)?, placement, shown: 1.0 })
    }

    /// The same, its lines shown with `shown` of their opacity.
    pub fn shown(self, shown: f64) -> Self {
        Self { shown, ..self }
    }

    fn view(&self, view: SilhouetteView) -> SilhouetteView {
        match view {
            SilhouetteView::Orthographic { toward_eye } => SilhouetteView::Orthographic { toward_eye: apply_vector(&self.inverse, toward_eye) },
            SilhouetteView::Perspective { eye } => SilhouetteView::Perspective { eye: apply_point(&self.inverse, eye) },
        }
    }
}

struct Prepared {
    // A weak identity prevents address reuse without retaining obsolete mesh buffers.
    _mesh: Weak<Mesh>,
    edges: PreparedSilhouettes,
}

#[derive(Default)]
pub(crate) struct Outlines {
    model: Option<u64>,
    bodies: usize,
    /// How many bodies a preview draws besides the model's, and what names them and their places.
    posed: (usize, u64),
    source: Option<Source>,
    prepared: HashMap<usize, Prepared>,
    making: Option<(Arc<Mesh>, SilhouetteBuilder)>,
    cancel: bool,
    cached_candidates: usize,
    view: Option<SilhouetteView>,
    body: usize,
    edge: usize,
    segments: Vec<[Vec3; 2]>,
    /// How much of each segment's opacity is shown, in their order.
    shown: Vec<f64>,
    /// How many of the segments, the last ones, are of posed bodies.
    posed_segments: usize,
    generation: u64,
}

impl Outlines {
    pub fn model(&self) -> Option<u64> {
        self.model
    }

    pub fn set_model(&mut self, model: Option<u64>, bodies: usize) {
        self.model = model;
        self.bodies = bodies;
        // A partially built tree is retired incrementally, never dropped by an orbit or edit.
        self.cancel = self.making.is_some();
        if bodies == 0 {
            self.prepared.clear();
            self.cached_candidates = 0;
        }
        if model.is_none() {
            self.posed = (0, 0);
        }
        self.view = None;
        self.restart();
    }

    /// The bodies a preview draws, asked for in [`Outlines::advance`] by the places after the
    /// model's own. Another pose classifies them alone again: the model's outlines stay, and
    /// topology under way is finished, not cancelled, so a part that moves every frame gets its own.
    pub fn set_posed(&mut self, posed: &[(Arc<Mesh>, Mat)]) {
        let mut key = DefaultHasher::new();
        for (mesh, placement) in posed {
            (Arc::as_ptr(mesh) as usize, placement.map(|column| column.map(f64::to_bits))).hash(&mut key);
        }
        let posed = if posed.is_empty() { (0, 0) } else { (posed.len(), key.finish()) };
        if self.posed == posed {
            return;
        }
        self.posed = posed;
        // Not reached yet, they are classified in their new places after the model's.
        if self.body >= self.bodies {
            self.body = self.bodies;
            self.edge = 0;
            self.source = None;
            let model = self.segments.len().saturating_sub(std::mem::take(&mut self.posed_segments));
            self.segments.truncate(model);
            self.shown.truncate(model);
            self.generation = self.generation.wrapping_add(1);
        }
    }

    fn restart(&mut self) {
        self.body = 0;
        self.edge = 0;
        self.source = None;
        self.segments.clear();
        self.shown.clear();
        self.posed_segments = 0;
        self.generation = self.generation.wrapping_add(1);
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    #[cfg(test)]
    pub fn segments(&self) -> &[[Vec3; 2]] {
        &self.segments
    }

    /// The segments, each with how much of its opacity is shown.
    pub fn lines(&self) -> impl Iterator<Item = ([Vec3; 2], f64)> + '_ {
        self.segments.iter().copied().zip(self.shown.iter().copied())
    }

    pub fn busy(&self) -> bool {
        self.making.is_some() || (self.body < self.bodies.saturating_add(self.posed.0) && self.segments.len() < MAX_SEGMENTS)
    }

    /// Sources are requested only as work reaches them, including placements and hidden bodies.
    /// Returns work consumed, so tests can assert a frame's bound without wall-clock timing.
    pub fn advance(&mut self, camera: &Camera, budget: usize, mut source: impl FnMut(usize) -> Option<Source>) -> usize {
        let view = if camera.fov > 0.0 {
            SilhouetteView::Perspective { eye: camera.eye() }
        } else {
            SilhouetteView::Orthographic { toward_eye: camera.back() }
        };
        if self.view != Some(view) {
            self.view = Some(view);
            self.restart();
        }
        let before = self.segments.len();
        let mut left = budget;
        while left > 0 && self.busy() {
            // Preparation does not depend on the camera or classification cursor. Complete
            // it even if an orbit restarted classification on an earlier placement.
            if let Some((mesh, builder)) = self.making.as_mut() {
                let done = if self.cancel { builder.discard(&mut left) } else { builder.advance(mesh, &mut left) };
                if !done {
                    break;
                }
                let Some((mesh, builder)) = self.making.take() else { break };
                if self.cancel {
                    self.cancel = false;
                    continue;
                }
                let Some(edges) = builder.finish() else { break };
                // Contiguous candidate buffers have a bounded total allocation. Evicted
                // topology is rebuilt incrementally if a later camera needs it.
                if self.cached_candidates.saturating_add(edges.candidates().len()) > MAX_CACHED_CANDIDATES || self.prepared.len() >= MAX_CACHED_MESHES
                {
                    self.prepared.clear();
                    self.cached_candidates = 0;
                }
                self.cached_candidates += edges.candidates().len();
                self.prepared.insert(Arc::as_ptr(&mesh) as usize, Prepared { _mesh: Arc::downgrade(&mesh), edges });
                continue;
            }
            if self.source.is_none() {
                left -= 1;
                self.source = source(self.body);
                if self.source.is_none() {
                    self.body += 1;
                }
                continue;
            }
            let Some(current) = self.source.as_ref() else { break };
            let key = Arc::as_ptr(&current.mesh) as usize;
            if let Some(prepared) = self.prepared.get(&key) {
                left -= 1;
                if let Some(edge) = prepared.edges.candidates().get(self.edge) {
                    self.edge += 1;
                    if let Some(segment) = edge.segment(current.view(view)) {
                        let segment = segment.map(|p| apply_point(&current.placement, p));
                        if segment.iter().all(|p| [p.x, p.y, p.z].iter().all(|v| v.is_finite() && v.abs() <= f64::from(f32::MAX))) {
                            self.segments.push(segment);
                            self.shown.push(current.shown);
                            self.posed_segments += usize::from(self.body >= self.bodies);
                        }
                    }
                } else {
                    self.body += 1;
                    self.edge = 0;
                    self.source = None;
                }
            } else {
                self.making = Some((current.mesh.clone(), SilhouetteBuilder::new(MAX_ADJACENCY_EDGES)));
            }
        }
        if self.segments.len() != before {
            self.generation = self.generation.wrapping_add(1);
        }
        budget - left
    }
}
