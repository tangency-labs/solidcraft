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
//! The runner side: [`install`] makes egui hand such viewports to [`render`], which runs each one's
//! pass with the input the host sent for its part ([`begin_pass`]) and keeps the output for the
//! runner to draw after the app's pass ([`end_pass`]).

use std::cell::RefCell;

use crate::protocol::Role;

/// The egui viewport a part is drawn as.
pub fn viewport_id(role: Role) -> egui::ViewportId {
    egui::ViewportId::from_hash_of(("craft_embed::surfaces", role))
}

#[derive(Clone, Default)]
struct HostCamera(Option<crate::protocol::Camera>);

fn camera_id() -> egui::Id {
    egui::Id::unique("craft_embed::surfaces::camera")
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
    egui::Id::unique("craft_embed::surfaces::clear")
}

/// The part of the panel the host's own controls leave uncovered, in the panel's points (`Resize`'s
/// `clear`): the app's view fills the whole panel and what it draws over the view keeps inside
/// this. `None` while the host covers none of it.
pub fn clear(ctx: &egui::Context) -> Option<egui::Rect> {
    ctx.data(|data| data.get_temp::<PanelClear>(clear_id())).and_then(|clear| clear.0)
}

/// The runner: the host said which part of the panel it leaves uncovered.
pub(crate) fn give_clear(ctx: &egui::Context, clear: Option<[f32; 4]>) {
    let rect = clear.filter(|r| r.iter().all(|v| v.is_finite()) && r[2] > 0.0 && r[3] > 0.0).map(|[x, y, w, h]| egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h)));
    ctx.data_mut(|data| data.insert_temp(clear_id(), PanelClear(rect)));
}

/// The parts the host shows on their own in this pass, with their sizes in points.
#[derive(Clone, Default)]
struct Placed(Vec<(Role, egui::Vec2)>);

fn placed_id() -> egui::Id {
    egui::Id::unique("craft_embed::surfaces::placed")
}

/// The size in points the host shows part `role` at, while it shows it on its own.
pub fn placed(ctx: &egui::Context, role: Role) -> Option<egui::Vec2> {
    ctx.data(|data| data.get_temp::<Placed>(placed_id())).and_then(|placed| placed.0.iter().find(|(placed, _)| *placed == role).map(|(_, size)| *size))
}

/// Draw part `role` with `add_contents` when the host shows it on its own, and return true: the app
/// then leaves the part out of its window. Returns false, drawing nothing, when the host does not.
pub fn show(ctx: &egui::Context, role: Role, mut add_contents: impl FnMut(&mut egui::Ui)) -> bool {
    if placed(ctx, role).is_none() {
        return false;
    }
    // The runner embeds every other viewport (a pop-out window) in the panel; this one goes to
    // `render`.
    let embedded = ctx.embed_viewports();
    ctx.set_embed_viewports(false);
    ctx.show_viewport_immediate(viewport_id(role), egui::ViewportBuilder::default(), |ui, _| add_contents(ui));
    ctx.set_embed_viewports(embedded);
    true
}

/// One pass of the app: the input of each placed part, taken by its viewport's pass, and what each
/// part's pass gave (`None`: a viewport with no part, run so egui gets its answer, never drawn).
#[derive(Default)]
struct Pass {
    inputs: Vec<(Role, egui::RawInput)>,
    outputs: Vec<(Option<Role>, egui::FullOutput)>,
}

thread_local! {
    static PASS: RefCell<Pass> = RefCell::default();
}

/// Make egui hand the parts' viewports to [`render`] on this thread.
pub(crate) fn install() {
    egui::Context::set_immediate_viewport_renderer(render);
}

/// Before the app's pass: the parts the host shows on their own and each one's input.
pub(crate) fn begin_pass(ctx: &egui::Context, parts: Vec<(Role, egui::RawInput)>) {
    let placed = parts.iter().map(|(role, input)| (*role, input.screen_rect.map_or(egui::Vec2::ZERO, |rect| rect.size()))).collect();
    ctx.data_mut(|data| data.insert_temp(placed_id(), Placed(placed)));
    PASS.with(|pass| *pass.borrow_mut() = Pass { inputs: parts, outputs: Vec::new() });
}

/// After the app's pass: what each part's pass gave, to draw into its textures.
pub(crate) fn end_pass(ctx: &egui::Context) -> Vec<(Option<Role>, egui::FullOutput)> {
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
    // Viewports the part itself opens are embedded in it.
    ctx.set_embed_viewports(true);
    let output = ctx.run_ui(input, |ui| viewport_ui_cb(ui));
    ctx.set_embed_viewports(false);
    PASS.with(|pass| pass.borrow_mut().outputs.push((role, output)));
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
        begin_pass(&ctx, vec![(Role::Ribbon, part)]);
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
        assert_eq!(parts[0].0, Some(Role::Ribbon));
        assert!(!parts[0].1.shapes.is_empty(), "the part drew its label");
        assert!(placed(&ctx, Role::Ribbon).is_none(), "placement lasts one pass");

        begin_pass(&ctx, Vec::new());
        let mut drew = false;
        let mut other = ctx.run_ui(egui::RawInput::default(), |ui| shown = show(ui.ctx(), Role::Ribbon, |_| drew = true));
        assert!(!shown && !drew, "a part the host does not show is drawn in the window");
        assert!(end_pass(&ctx).is_empty());

        // This egui's texture lists must be applied before they drop.
        for output in [&mut root, &mut other].into_iter().chain(parts.iter_mut().map(|(_, output)| output)) {
            output.textures_delta.set.clear();
            output.textures_delta.free.clear();
        }
    }
}
