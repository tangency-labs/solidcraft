//! Feature `surfaces` for an app run by [`crate::eframe_guest::run`] with
//! [`crate::eframe_guest::Options::parts`]: parts of the app's interface that the host shows on
//! their own, in its own window (the app's ribbon in the host's ribbon).
//!
//! The app draws a part with [`show`] where it would draw it in its window. While the host shows the
//! part on its own, `show` draws it as an egui viewport of its own and returns true, and the app
//! leaves the part out of its window; the runner draws that viewport into the part's textures.
//! Otherwise `show` draws nothing and returns false, and the app draws the part in its window as
//! usual. One egui context draws every surface, so the app's state stays in one place.
//!
//! The runner side on the desktop: [`install`] makes egui hand such viewports to [`render`], which
//! runs each one's pass with the input the host sent for its part ([`begin_pass`]) and keeps the
//! output for the runner to draw after the app's pass ([`end_pass`]). In the browser the app's one
//! page holds every surface ([`page`]): `show` draws a placed part in an area of the page where the
//! host shows it.

use crate::protocol::Role;

/// The egui viewport a part is drawn as.
pub fn viewport_id(role: Role) -> egui::ViewportId {
    egui::ViewportId::from_hash_of(("craft_dock::surfaces", role))
}

#[derive(Clone, Default)]
struct HostCamera(Option<crate::protocol::Camera>);

fn camera_id() -> egui::Id {
    egui::Id::unique("craft_dock::surfaces::camera")
}

/// The host's camera, for drawing the `Layer3d` part (feature `layer3d`), once it sent one.
pub fn camera(ctx: &egui::Context) -> Option<crate::protocol::Camera> {
    ctx.data(|data| data.get_temp::<HostCamera>(camera_id())).and_then(|camera| camera.0)
}

/// The runner: the host's camera moved.
pub(crate) fn give_camera(ctx: &egui::Context, camera: crate::protocol::Camera) {
    ctx.data_mut(|data| data.insert_temp(camera_id(), HostCamera(Some(camera))));
}

#[derive(Clone, Default)]
struct PanelClear(Option<egui::Rect>);

fn clear_id() -> egui::Id {
    egui::Id::unique("craft_dock::surfaces::clear")
}

/// The part of the panel the host's own controls leave uncovered, in the panel's points
/// (`surface.resize`'s `clear`): the app's view fills the whole panel and what it draws over the
/// view keeps inside this. `None` while the host covers none of it.
pub fn clear(ctx: &egui::Context) -> Option<egui::Rect> {
    ctx.data(|data| data.get_temp::<PanelClear>(clear_id())).and_then(|clear| clear.0)
}

/// The runner: the host said which part of the panel it leaves uncovered.
pub(crate) fn give_clear(ctx: &egui::Context, clear: Option<[f32; 4]>) {
    let rect = clear
        .filter(|r| r.iter().all(|v| v.is_finite()) && r[2] > 0.0 && r[3] > 0.0)
        .map(|[x, y, w, h]| egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h)));
    ctx.data_mut(|data| data.insert_temp(clear_id(), PanelClear(rect)));
}

/// The parts the host shows on their own in this pass, with their sizes in points and, in a page
/// that holds every surface, where each lies in it.
#[derive(Clone, Default)]
struct Placed(Vec<(Role, egui::Vec2, Option<egui::Pos2>)>);

fn placed_id() -> egui::Id {
    egui::Id::unique("craft_dock::surfaces::placed")
}

/// The size in points the host shows part `role` at, while it shows it on its own.
pub fn placed(ctx: &egui::Context, role: Role) -> Option<egui::Vec2> {
    ctx.data(|data| data.get_temp::<Placed>(placed_id()))
        .and_then(|placed| placed.0.iter().find(|(placed, _, _)| *placed == role).map(|(_, size, _)| *size))
}

/// Where part `role` lies in the app's page, while the host shows it on its own there.
fn placed_at(ctx: &egui::Context, role: Role) -> Option<egui::Rect> {
    ctx.data(|data| data.get_temp::<Placed>(placed_id())).and_then(|placed| {
        placed.0.iter().find(|(placed, _, _)| *placed == role).and_then(|(_, size, at)| at.map(|at| egui::Rect::from_min_size(at, *size)))
    })
}

/// Draw part `role` with `add_contents` when the host shows it on its own, and return true: the app
/// then leaves the part out of its window. Returns false, drawing nothing, when the host does not.
///
/// `add_contents` gets a `Ui` of the part's size. The part's pass is laid out in the room the host
/// gave it (feature `popups`), so a menu or tooltip the part opens has the host's window to go to;
/// the runner draws those on their own ([`crate::protocol::Surface::Popups`]).
pub fn show(ctx: &egui::Context, role: Role, mut add_contents: impl FnMut(&mut egui::Ui)) -> bool {
    let Some(size) = placed(ctx, role) else {
        return false;
    };
    // In a page that holds every surface: in an area of the page where the host shows the part.
    if let Some(rect) = placed_at(ctx, role) {
        egui::Area::new(viewport_id(role).0.with("part")).order(egui::Order::Middle).fixed_pos(rect.min).constrain(false).show(ctx, |ui| {
            let mut part = ui.new_child(egui::UiBuilder::new().max_rect(rect));
            part.set_clip_rect(rect);
            add_contents(&mut part);
            ui.allocate_rect(rect, egui::Sense::hover());
        });
        return true;
    }
    // The runner draws every other viewport (a pop-out window) inside the panel; this one goes to
    // `render`.
    let embedded = ctx.embed_viewports();
    ctx.set_embed_viewports(false);
    ctx.show_viewport_immediate(viewport_id(role), egui::ViewportBuilder::default(), |ui, _| {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        let mut part = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        part.set_clip_rect(rect);
        add_contents(&mut part);
    });
    ctx.set_embed_viewports(embedded);
    true
}

/// The desktop's runner draws each placed part offscreen ([`crate::ui`]), on the window thread.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use offscreen::{begin_pass, end_pass, install};

#[cfg(not(target_arch = "wasm32"))]
mod offscreen {
    use std::cell::RefCell;

    use super::{Placed, placed_id, viewport_id};
    use crate::protocol::Role;

    /// What one part's pass gave: `role` is `None` for a viewport with no part, run so egui gets its
    /// answer and never drawn.
    pub(crate) struct PartOutput {
        pub(crate) role: Option<Role>,
        pub(crate) output: egui::FullOutput,
        /// Where the part's open menus and tooltips are, in its points: what it painted on the
        /// Foreground and Tooltip layers. `None`: none is open.
        pub(crate) popups: Option<egui::Rect>,
    }

    /// One pass of the app: the input of each placed part, taken by its viewport's pass, and what each
    /// part's pass gave.
    #[derive(Default)]
    struct Pass {
        inputs: Vec<(Role, egui::RawInput)>,
        outputs: Vec<PartOutput>,
    }

    thread_local! {
        static PASS: RefCell<Pass> = RefCell::default();
    }

    /// Make egui hand the parts' viewports to [`render`] on this thread.
    pub(crate) fn install() {
        egui::Context::set_immediate_viewport_renderer(render);
    }

    /// Before the app's pass: the parts the host shows on their own, each with its size in points and
    /// its input (whose screen is the part's room).
    pub(crate) fn begin_pass(ctx: &egui::Context, parts: Vec<(Role, egui::Vec2, egui::RawInput)>) {
        let placed = parts.iter().map(|(role, size, _)| (*role, *size, None)).collect();
        ctx.data_mut(|data| data.insert_temp(placed_id(), Placed(placed)));
        let inputs = parts.into_iter().map(|(role, _, input)| (role, input)).collect();
        PASS.with(|pass| *pass.borrow_mut() = Pass { inputs, outputs: Vec::new() });
    }

    /// After the app's pass: what each part's pass gave, to draw into its textures.
    pub(crate) fn end_pass(ctx: &egui::Context) -> Vec<PartOutput> {
        ctx.data_mut(|data| data.remove::<Placed>(placed_id()));
        PASS.with(|pass| std::mem::take(&mut *pass.borrow_mut()).outputs)
    }

    /// egui's immediate viewport renderer: run a part's pass, inside the app's, with its input.
    fn render(ctx: &egui::Context, viewport: egui::ImmediateViewport<'_>) {
        let egui::ImmediateViewport { ids, mut viewport_ui_cb, .. } = viewport;
        let taken = PASS.with(|pass| {
            let mut pass = pass.borrow_mut();
            let at = pass.inputs.iter().position(|(role, _)| viewport_id(*role) == ids.this)?;
            Some(pass.inputs.remove(at))
        });
        let (role, mut input) = match taken {
            Some((role, input)) => (Some(role), input),
            None => {
                log::warn!("a viewport with no placed part was drawn as one; it is not shown");
                (None, egui::RawInput::default())
            }
        };
        // egui reads the pass's own viewport from its input.
        input.viewport_id = ids.this;
        input.viewports.entry(ids.this).or_default();
        // Viewports the part itself opens are drawn inside it.
        ctx.set_embed_viewports(true);
        let mut popups = None;
        let output = ctx.run_ui(input, |ui| {
            viewport_ui_cb(ui);
            popups = popups_rect(ui.ctx());
        });
        ctx.set_embed_viewports(false);
        PASS.with(|pass| pass.borrow_mut().outputs.push(PartOutput { role, output, popups }));
    }

    use super::popups_rect;
}

/// What the viewport being run has painted this pass on the Foreground and Tooltip layers (its
/// menus, popups and tooltips), seen: `None` when nothing.
fn popups_rect(ctx: &egui::Context) -> Option<egui::Rect> {
    let layers = ctx.memory(|memory| memory.areas().visible_layer_ids());
    ctx.graphics(|graphics| {
        layers
            .iter()
            .filter(|layer| matches!(layer.order, egui::Order::Foreground | egui::Order::Tooltip))
            .filter_map(|layer| graphics.get(*layer))
            .flat_map(|list| list.all_entries())
            .map(|clipped| clipped.shape.visual_bounding_rect().intersect(clipped.clip_rect))
            .filter(|rect| rect.is_positive() && rect.is_finite())
            .reduce(|a, b| a.union(b))
    })
}

/// The runner of an app whose one page holds every surface (the `iframe` presentation): where the
/// host shows the panel and each part in the page, from its notes, and where the placed part's
/// popups are, for the host to let them through its clip.
pub mod page {
    use super::{PanelClear, Placed, clear_id, placed_id, popups_rect};
    use crate::protocol::{GuestNote, HostNote, PartPlaced, PartRemoved, PopupsShown, Resize, Role};

    /// The panel's rectangle in the page, in the app's points.
    #[derive(Clone, Copy, Default)]
    struct Panel(Option<egui::Rect>);

    /// The popups last said to the host, by part.
    #[derive(Clone, Default)]
    struct Said(Vec<(Role, Option<[f32; 4]>)>);

    /// The pixels in a point of each placed part's messages.
    #[derive(Clone, Default)]
    struct Scales(Vec<(Role, f32)>);

    fn scales_id() -> egui::Id {
        egui::Id::unique("craft_dock::surfaces::page::scales")
    }

    fn panel_id() -> egui::Id {
        egui::Id::unique("craft_dock::surfaces::page::panel")
    }

    fn said_id() -> egui::Id {
        egui::Id::unique("craft_dock::surfaces::page::said")
    }

    /// A length of a host's message (in its points, `scale` pixels each) in the app's points.
    fn points(ctx: &egui::Context, value: f32, scale: f32) -> f32 {
        value * scale / ctx.pixels_per_point()
    }

    /// Take a note of the presentation's: a resize says where the panel lies in the page and what
    /// of it the host leaves uncovered (given to the app in the page's points, over the panel's
    /// that [`crate::handoff::GuestSide::note`] gave), a part placed or removed where the host
    /// shows it. Other notes are the browser's: it sizes and shows the page.
    pub fn note(ctx: &egui::Context, note: &HostNote) {
        match *note {
            HostNote::Resize(Resize { size, scale, clear, at, .. }) => {
                let at = at.map_or(egui::Pos2::ZERO, |[x, y]| egui::pos2(points(ctx, x, scale), points(ctx, y, scale)));
                let size = egui::vec2(size.width as f32 / ctx.pixels_per_point(), size.height as f32 / ctx.pixels_per_point());
                let clear = clear.map(|[x, y, w, h]| {
                    egui::Rect::from_min_size(
                        at + egui::vec2(points(ctx, x, scale), points(ctx, y, scale)),
                        egui::vec2(points(ctx, w, scale), points(ctx, h, scale)),
                    )
                });
                ctx.data_mut(|data| {
                    data.insert_temp(panel_id(), Panel(Some(egui::Rect::from_min_size(at, size))));
                    data.insert_temp(clear_id(), PanelClear(clear));
                });
            }
            HostNote::PartPlaced(PartPlaced { role, size, scale, at, .. }) => {
                let size = egui::vec2(size.width as f32 / ctx.pixels_per_point(), size.height as f32 / ctx.pixels_per_point());
                let at = at.map(|[x, y]| egui::pos2(points(ctx, x, scale), points(ctx, y, scale)));
                ctx.data_mut(|data| {
                    let placed = data.get_temp_mut_or_default::<Placed>(placed_id());
                    placed.0.retain(|(placed, _, _)| *placed != role);
                    placed.0.push((role, size, at));
                    let scales = data.get_temp_mut_or_default::<Scales>(scales_id());
                    scales.0.retain(|(placed, _)| *placed != role);
                    scales.0.push((role, scale));
                });
            }
            HostNote::PartRemoved(PartRemoved { role }) => ctx.data_mut(|data| {
                data.get_temp_mut_or_default::<Placed>(placed_id()).0.retain(|(placed, _, _)| *placed != role);
                data.get_temp_mut_or_default::<Scales>(scales_id()).0.retain(|(placed, _)| *placed != role);
            }),
            _ => return,
        }
        ctx.request_repaint();
    }

    /// The panel's rectangle in the page, in the app's points, once the host has placed it: the
    /// app draws its window's interface there.
    pub fn panel(ctx: &egui::Context) -> Option<egui::Rect> {
        ctx.data(|data| data.get_temp::<Panel>(panel_id())).and_then(|panel| panel.0)
    }

    /// After the app's pass: for each placed part whose popups moved, the note that tells the
    /// host where they are now (`popups.shown`), in the part's points. The page's popups are one
    /// set: they go with each part, whose room is the whole page.
    pub fn popups(ctx: &egui::Context) -> Vec<GuestNote> {
        let (placed, scales) =
            ctx.data(|data| (data.get_temp::<Placed>(placed_id()).unwrap_or_default(), data.get_temp::<Scales>(scales_id()).unwrap_or_default()));
        let shown = popups_rect(ctx);
        let mut said = ctx.data(|data| data.get_temp::<Said>(said_id())).unwrap_or_default();
        let mut notes = Vec::new();
        for (role, _, at) in placed.0 {
            let (Some(at), Some(scale)) = (at, scales.0.iter().find(|(placed, _)| *placed == role).map(|(_, scale)| *scale)) else { continue };
            // From the app's points to the part's message points.
            let to_part = ctx.pixels_per_point() / scale;
            let rect = shown.map(|r| [(r.min.x - at.x) * to_part, (r.min.y - at.y) * to_part, r.width() * to_part, r.height() * to_part]);
            if said.0.iter().any(|(was, before)| *was == role && *before == rect) {
                continue;
            }
            said.0.retain(|(was, _)| *was != role);
            said.0.push((role, rect));
            notes.push(GuestNote::PopupsShown(PopupsShown { role, rect }));
        }
        ctx.data_mut(|data| data.insert_temp(said_id(), said));
        notes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A placed part is drawn as its own pass with its own input and is left out of the app's;
    /// a part the host does not show draws nothing.
    #[test]
    fn a_placed_part_is_its_own_pass() {
        install();
        let ctx = egui::Context::default();
        let size = egui::vec2(300.0, 40.0);
        let part = egui::RawInput {
            viewport_id: viewport_id(Role::Ribbon),
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        };
        begin_pass(&ctx, vec![(Role::Ribbon, size, part)]);
        let mut seen = None;
        let mut shown = false;
        let mut root = ctx.run_ui(egui::RawInput::default(), |ui| {
            shown = show(ui.ctx(), Role::Ribbon, |ui| {
                seen = Some(ui.ctx().viewport_id());
                ui.label("tools");
            });
        });
        let mut parts = end_pass(&ctx);
        assert!(shown);
        assert_eq!(seen, Some(viewport_id(Role::Ribbon)));
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].role, Some(Role::Ribbon));
        assert!(!parts[0].output.shapes.is_empty(), "the part drew its label");
        assert_eq!(parts[0].popups, None, "it opened no menu");
        assert!(placed(&ctx, Role::Ribbon).is_none(), "placement lasts one pass");

        begin_pass(&ctx, Vec::new());
        let mut drew = false;
        let mut other = ctx.run_ui(egui::RawInput::default(), |ui| shown = show(ui.ctx(), Role::Ribbon, |_| drew = true));
        assert!(!shown && !drew, "a part the host does not show is drawn in the window");
        assert!(end_pass(&ctx).is_empty());

        // This egui's texture lists must be applied before they drop.
        for output in [&mut root, &mut other].into_iter().chain(parts.iter_mut().map(|part| &mut part.output)) {
            output.textures_delta.set.clear();
            output.textures_delta.free.clear();
        }
    }
}
