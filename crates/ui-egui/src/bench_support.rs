//! Setup-only access to the Browser's row renderer for the headless benchmark.

use crate::scenario::Harness;
use crate::semantic_content::{self, ContentOwner, ContentRequest};

/// Count the real expanded rows, including those normally clipped below the card.
pub fn expanded_browser_rows(h: &mut Harness) -> Result<usize, &'static str> {
    let card = crate::scenario::rect_of("browser:card").ok_or("Browser card is hidden")?;
    let input = egui::RawInput { screen_rect: Some(h.ctx.content_rect()), ..Default::default() };
    let mut fits = false;
    let _ = h.ctx.run_ui(input, |ui| {
        // Give just the tree enough space to publish every row once during setup.
        let bounds = egui::Rect::from_min_size(ui.min_rect().min, egui::vec2(card.width(), 1_000_000.0));
        let mut tree = ui.new_child(egui::UiBuilder::new().max_rect(bounds));
        tree.set_clip_rect(bounds);
        semantic_content::begin(&mut h.app, ui.ctx());
        semantic_content::show(&mut h.app, &mut tree, ContentOwner::BROWSER, ContentRequest::Browser { shrink_height: true });
        fits = tree.min_rect().bottom() < bounds.bottom();
    });
    fits.then(|| crate::browser::drawn_rows().len()).ok_or("expanded Browser exceeds counting area")
}
