//! One bounded batch in flight per staged open. Dropping the port on cancellation
//! terminates the worker. Storage failures behave exactly like a cache miss.
use crate::{files, form_check_worker::Port};
use solidcraft_engine::doc::ModelState;
use solidcraft_ui_egui::SolveApp;
use solidcraft_web::{Kind, frame, mesh_wire as wire, read};
use std::{cell::RefCell, rc::Rc, sync::Arc};
use wasm_bindgen_futures::spawn_local;

#[derive(Default)]
pub(crate) struct Loader(Option<Open>);

struct Open {
    serial: u64,
    world: Arc<ModelState>,
    queue: Vec<usize>,
    port: Option<Port>,
    ready: bool,
    pending: Option<Batch>,
    build: Option<String>,
    slot: usize,
    cached: bool,
    since: f64,
}

struct Batch {
    indices: Vec<usize>,
    input: Vec<u8>,
    key: Option<[u8; 32]>,
    lookup: Option<Rc<RefCell<Option<Vec<u8>>>>>,
    sent: bool,
}

impl Loader {
    pub(crate) fn tick(&mut self, app: &mut SolveApp, ctx: &egui::Context, persist: bool) {
        let Some((serial, world)) = app.file_load.browser_mesh_work() else {
            self.0 = None;
            return;
        };
        let now = ctx.input(|i| i.time);
        if !self.0.as_ref().is_some_and(|o| o.serial == serial && Arc::ptr_eq(&o.world, &world)) {
            // Show repeated components first. All rigid copies share one cell.
            let mut counts = std::collections::HashMap::new();
            for id in world.bodies.iter().filter_map(|b| b.placed_definition()) {
                *counts.entry(id).or_insert(0usize) += 1;
            }
            let mut seen = std::collections::HashSet::new();
            let mut queue: Vec<_> = world
                .bodies
                .iter()
                .enumerate()
                .filter_map(|(i, b)| (!b.reference_ready() && b.placed_definition().is_none_or(|id| seen.insert(id))).then_some(i))
                .collect();
            solidcraft_math::sort::by_key(&mut queue, |&i| {
                world.bodies.get(i).and_then(|b| b.placed_definition()).and_then(|id| counts.get(&id)).copied().unwrap_or(1)
            });
            // Only a content-named release can reuse disk entries across visits.
            let build = web_sys::window()
                .and_then(|w| w.document())
                .and_then(|d| d.query_selector("link[rel='preload'][href$='_bg.wasm']").ok().flatten())
                .and_then(|e| e.get_attribute("href"))
                .filter(|s| persist && s.contains("solidcraft-web-"));
            self.0 = Some(Open { serial, world, queue, port: None, ready: false, pending: None, build, slot: 0, cached: false, since: now });
        }
        let Some(open) = self.0.as_mut() else { return };
        let finished = now - open.since > 60. || open.advance(ctx, now).is_err() || (open.pending.is_none() && open.queue.is_empty());
        let done = open.world.bodies.iter().filter(|b| b.reference_ready()).count();
        let finished = finished || done == open.world.bodies.len();
        app.file_load.browser_mesh_progress(serial, done, open.cached, finished);
        if finished {
            self.0 = None;
        }
        ctx.request_repaint();
    }
}

impl Open {
    fn accept(&self, indices: &[usize], data: &[u8]) -> bool {
        let Some(meshes) = wire::decode(data, indices.len()) else { return false };
        let mut accepted = true;
        for (&i, mesh) in indices.iter().zip(meshes) {
            accepted &= self.world.bodies.get(i).is_some_and(|b| b.accept_reference(mesh));
        }
        accepted
    }
    fn advance(&mut self, ctx: &egui::Context, now: f64) -> Result<(), ()> {
        if let Some(mut batch) = self.pending.take() {
            if let Some(slot) = &batch.lookup {
                let entry = slot.borrow_mut().take();
                let Some(entry) = entry else {
                    self.pending = Some(batch);
                    return Ok(());
                };
                self.cached = batch.key.as_ref().and_then(|k| wire::checked(k, &entry)).is_some_and(|data| self.accept(&batch.indices, data));
                batch.lookup = None;
            }
            if !self.cached {
                if self.port.is_none() {
                    self.port = Some(Port::open(ctx).map_err(|_| ())?);
                }
                let port = self.port.as_ref().ok_or(())?;
                let id = self.slot as u64;
                let mut received = false;
                if let Some(bytes) = port.receive() {
                    let bytes = bytes.map_err(|_| ())?;
                    match read(&bytes).map_err(|_| ())? {
                        (Kind::Ready, 0, _) if !self.ready => self.ready = true,
                        (Kind::Meshed, job, data) if job == id && batch.sent => {
                            if self.accept(&batch.indices, data)
                                && let Some(k) = batch.key
                                && data.len() + 32 <= files::MESH_FILE_LIMIT
                            {
                                let entry = wire::seal(&k, data);
                                let slot = self.slot;
                                spawn_local(async move {
                                    let _ = files::store_mesh(slot, &entry).await;
                                });
                            }
                            received = true;
                        }
                        _ => return Err(()),
                    }
                }
                if !received {
                    if self.ready && !batch.sent {
                        if !port.post(&frame(Kind::Mesh, id, &batch.input).map_err(|_| ())?) {
                            return Err(());
                        }
                        batch.sent = true;
                    }
                    self.pending = Some(batch);
                    return Ok(());
                }
            }
        }
        self.since = now;
        let mut input = Vec::new();
        let mut indices = Vec::new();
        // A small first packet makes repeated parts visible quickly. Amortize
        // worker round trips and persistent file reads over larger batches
        // after that, with a byte budget for complex definitions.
        let count = if self.slot == 0 { 8 } else { wire::BATCH };
        for _ in 0..count {
            let Some(i) = self.queue.pop() else { break };
            let body = self.world.bodies.get(i).ok_or(())?;
            if !body.reference_ready() && wire::append(&mut input, body) {
                indices.push(i);
            }
            if input.len() > 768 * 1024 {
                break;
            }
        }
        if !indices.is_empty() {
            self.slot += 1;
            let key = self.build.as_ref().filter(|_| self.slot <= files::MESH_SLOTS).map(|b| wire::key(b, &input));
            let lookup = key.map(|_| {
                let result = Rc::new(RefCell::new(None));
                let out = result.clone();
                let slot = self.slot;
                let ctx = ctx.clone();
                spawn_local(async move {
                    let bytes = files::load_mesh(slot).await.unwrap_or_default();
                    *out.borrow_mut() = Some(bytes);
                    ctx.request_repaint();
                });
                result
            });
            if lookup.is_none() {
                self.cached = false;
            }
            self.pending = Some(Batch { indices, input, key, lookup, sent: false });
        }
        Ok(())
    }
}
