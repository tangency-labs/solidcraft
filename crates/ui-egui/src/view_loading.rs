//! The 3D view while its pipelines still compile beside the window (#1210): the grid the view is
//! about to draw, softly pulsing, and a bar with the share of the pipelines that are done. Drawn
//! with egui's own painter, only while the view loads; then it fades to the real grid.

use std::sync::Arc;

use cad_geom::det::DetMath;
use egui::{Align2, Color32, Context, FontId, Painter, Rect, Shape, Stroke, vec2};
use solidcraft_theme::Tokens;
use solidcraft_viewport_gpu::concurrent::Progress;

use crate::SolveApp;
use crate::viewport::Proj;

/// One pulse, in seconds.
const PULSE: f64 = 2.4;
/// The fade to the real grid, in seconds.
const FADE: f64 = 0.2;
/// The longest piece of a line drawn in one colour, in points, so the pulse has no edges.
const STEP: f32 = 24.0;
/// Loading for longer than this, in seconds, the view also says in words what it waits for.
const LONG: f64 = 10.0;

/// The loading view's state, kept with the viewport.
#[derive(Default)]
pub struct Loading {
    /// The pipelines done; `None` when nobody counts them, and then there is no bar.
    pub progress: Option<Arc<Progress>>,
    /// The processor draws the window and compiles: a few frames a second leave it to the compile.
    pub software: bool,
    since: Option<f64>,
    ready: Option<f64>,
}

impl Loading {
    /// Whether it is on screen: the pipelines compile, or it still fades.
    #[cfg(test)]
    pub(crate) fn shown(&self) -> bool {
        self.since.is_some()
    }
}

/// Draw the loading view over the frame while the pipelines compile, and its fade once they are in
/// use. Nothing (and no repaint) at any other time.
pub(crate) fn paint(app: &mut SolveApp, ctx: &Context, painter: &Painter, proj: &Proj) {
    let now = ctx.input(|i| i.time);
    let still = solidcraft_theme::panel_motion_duration(ctx, false) == 0.0;
    let preparing = app.viewport.gpu_preparing;
    let loading = &mut app.viewport.loading;
    let strength = if preparing {
        loading.ready = None;
        loading.since.get_or_insert(now);
        1.0
    } else {
        if loading.since.is_none() {
            return;
        }
        let gone = (now - *loading.ready.get_or_insert(now)) / FADE;
        if still || gone >= 1.0 || app.viewport.gpu.is_none() {
            *loading = Loading::default();
            return;
        }
        1.0 - gone as f32
    };
    let since = now - loading.since.unwrap_or(now);
    let share = loading.progress.as_ref().map(|p| p.share());
    let frame = if loading.software { 100 } else { 33 };
    // With motion off only the bar moves.
    ctx.request_repaint_after(std::time::Duration::from_millis(if still && preparing { 250 } else { frame }));

    let t = Tokens::get();
    let centre = proj.rect.center();
    let reach = proj.rect.size().length().max(1.0) / 2.0;
    crate::viewport::grid_on_screen(app, proj, |[a, b], major, alpha| {
        // The minor lines stay faint and still; the pulse runs outwards along the major ones.
        if major < 0.5 {
            let ink = t.grid.gamma_multiply(alpha * strength * 0.5);
            painter.add(Shape::line_segment([a, b], Stroke::new(0.7, ink)));
            return;
        }
        let steps = (a.distance(b) / STEP).ceil().clamp(1.0, 64.0) as u16;
        let at = |i: u16| a.lerp(b, f32::from(i) / f32::from(steps));
        for i in 0..steps {
            let (from, to) = (at(i), at(i + 1));
            if !proj.rect.intersects(Rect::from_two_pos(from, to)) {
                continue;
            }
            let away = f64::from(from.lerp(to, 0.5).distance(centre) / reach);
            let pulse = if still { 0.5 } else { 0.5 - 0.5 * ((since / PULSE - away * 0.6) * std::f64::consts::TAU).det_cos() } as f32;
            let ink = mix(mix(t.grid, t.grid_major, major), t.accent, pulse * 0.6);
            painter.add(Shape::line_segment([from, to], Stroke::new(1.0, ink.gamma_multiply(alpha * strength * (0.4 + 0.6 * pulse)))));
        }
    });

    let bar = Rect::from_center_size(centre + vec2(0.0, proj.rect.height() * 0.25), vec2((proj.rect.width() * 0.5).min(240.0), 3.0));
    if let Some(share) = share {
        painter.rect_filled(bar, 1.5, t.text_dim.gamma_multiply(strength * 0.35));
        let done = Rect::from_min_size(bar.min, vec2(bar.width() * share, bar.height()));
        painter.rect_filled(done, 1.5, t.accent.gamma_multiply(strength));
    }
    if preparing && since >= LONG {
        painter.text(
            bar.center_bottom() + vec2(0.0, t.space_8),
            Align2::CENTER_TOP,
            app.tr_by_id("starting.view"),
            FontId::proportional(t.font_body),
            t.text_dim,
        );
    }
}

fn mix(a: Color32, b: Color32, share: f32) -> Color32 {
    a.lerp_to_gamma(b, share)
}
