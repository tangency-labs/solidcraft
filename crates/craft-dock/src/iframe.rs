//! Feature `iframe`, the host's presentation on the web (docs/docking-protocol.md, "Web: the
//! iframe", "Size and visibility"): the guest's own page in an `iframe` the host places over the
//! panel. The browser composites the page and gives it its input; the host only moves, sizes,
//! shows, hides and clips it.

#[cfg(target_arch = "wasm32")]
pub use page::GuestFrame;

/// A rectangle of the host's page in CSS pixels, from its top left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl PageRect {
    fn right(&self) -> f64 {
        self.x + self.width
    }

    fn bottom(&self) -> f64 {
        self.y + self.height
    }
}

/// The CSS `clip-path` that shows the `iframe` placed at `frame` everywhere but under `holes`
/// (the host's own overlays, in page pixels): the frame's outline and, with the even-odd rule, a
/// hole for each rectangle of the holes' union, cut into rectangles that do not overlap (two
/// overlapping holes would otherwise show the page again where they meet). `None`: no hole
/// meets the frame.
pub fn clip_path(frame: PageRect, holes: &[PageRect]) -> Option<String> {
    // The holes in the frame's own coordinates, cut to it.
    let cut: Vec<[f64; 4]> = holes
        .iter()
        .map(|h| {
            [(h.x - frame.x).max(0.0), (h.y - frame.y).max(0.0), (h.right() - frame.x).min(frame.width), (h.bottom() - frame.y).min(frame.height)]
        })
        .filter(|[x0, y0, x1, y1]| x1 > x0 && y1 > y0)
        .collect();
    if cut.is_empty() {
        return None;
    }
    let edges = |a: usize, b: usize| {
        let mut v: Vec<f64> = cut.iter().flat_map(|r| [r[a], r[b]]).collect();
        v.sort_by(f64::total_cmp);
        v.dedup();
        v
    };
    let (xs, ys) = (edges(0, 2), edges(1, 3));
    let covered = |x: f64, y: f64| cut.iter().any(|[x0, y0, x1, y1]| *x0 <= x && x < *x1 && *y0 <= y && y < *y1);
    let mut path = format!("M0 0H{w}V{h}H0Z", w = frame.width, h = frame.height);
    for row in ys.windows(2) {
        let (y0, y1) = (row[0], row[1]);
        // Each run of covered cells along the row is one rectangle.
        let mut run: Option<f64> = None;
        for column in xs.windows(2) {
            let (x0, x1) = (column[0], column[1]);
            match (covered(x0, y0), run) {
                (true, None) => run = Some(x0),
                (false, Some(start)) => {
                    path.push_str(&format!("M{start} {y0}H{x0}V{y1}H{start}Z"));
                    run = None;
                }
                _ => {}
            }
            if let (Some(start), Some(last)) = (run, xs.last())
                && x1 == *last
            {
                path.push_str(&format!("M{start} {y0}H{x1}V{y1}H{start}Z"));
                run = None;
            }
        }
    }
    Some(format!("path(evenodd, \"{path}\")"))
}

#[cfg(target_arch = "wasm32")]
mod page {
    use wasm_bindgen::JsCast as _;
    use wasm_bindgen::JsValue;
    use web_sys::{CssStyleDeclaration, Element, HtmlElement, HtmlIFrameElement, Window};

    use super::{PageRect, clip_path};
    use crate::session::web::Origin;
    use crate::{Error, Result};

    /// What the guest's page may do in its `iframe`: scripts, its own origin's storage, downloads
    /// (a saved file), and nothing else; no navigating the host's page, no popups.
    const SANDBOX: &str = "allow-scripts allow-same-origin allow-downloads";

    /// The permissions policy of the guest's `iframe`: the clipboard, which the browser gives the
    /// page itself (no `clipboard` feature on the web). The browser reads it when the page loads, so
    /// it is given to every guest the host docks, before any session.
    const ALLOW: &str = "clipboard-read; clipboard-write";

    /// A browser call that failed, as the crate's error.
    fn js_error(call: &str, e: JsValue) -> Error {
        Error(crate::js_failure(call, &e))
    }

    /// The guest's `iframe` in the host's page. It starts hidden; dropping it removes the
    /// `iframe`, which ends the guest's page.
    pub struct GuestFrame {
        iframe: HtmlIFrameElement,
        url: String,
        origin: Origin,
        shown: bool,
        rect: Option<PageRect>,
        /// The host's overlays the page is clipped around, and whether it takes the pointer.
        holes: Vec<PageRect>,
        interactive: bool,
        /// Placed and drawing, but not shown yet: transparent and taking no pointer. A browser
        /// keeps drawing a transparent page, where a hidden one stops.
        veiled: bool,
    }

    impl GuestFrame {
        /// Load the guest page at `url` in a new `iframe` in `parent`, an element that fills the
        /// host page from its top left (its `body`). `title` names the frame to assistive
        /// technology.
        pub fn open(parent: &Element, url: &str, title: &str) -> Result<GuestFrame> {
            let origin = Origin::of_url(url).map_err(|e| Error(e.to_string()))?;
            let document = parent.owner_document().ok_or_else(|| Error("the page has no document".to_owned()))?;
            let iframe: HtmlIFrameElement = document
                .create_element("iframe")
                .map_err(|e| js_error("createElement", e))?
                .dyn_into()
                .map_err(|_| Error("an iframe element that is not one".to_owned()))?;
            iframe.set_title(title);
            iframe.set_attribute("sandbox", SANDBOX).map_err(|e| js_error("setAttribute", e))?;
            iframe.set_attribute("allow", ALLOW).map_err(|e| js_error("setAttribute", e))?;
            let style = HtmlElement::style(&iframe);
            for (property, value) in [("position", "absolute"), ("border", "0"), ("margin", "0"), ("padding", "0"), ("visibility", "hidden")] {
                set(&style, property, value)?;
            }
            iframe.set_src(url);
            parent.append_child(&iframe).map_err(|e| js_error("appendChild", e))?;
            Ok(GuestFrame { iframe, url: url.to_owned(), origin, shown: false, rect: None, holes: Vec::new(), interactive: true, veiled: false })
        }

        /// Load the guest's page again, a fresh page in the same `iframe`.
        pub fn reload(&self) {
            self.iframe.set_src(&self.url);
        }

        /// Place the `iframe` over `rect` of the page; the guest's page resizes with it.
        pub fn place(&mut self, rect: PageRect) -> Result<()> {
            if self.rect == Some(rect) {
                return Ok(());
            }
            let style = HtmlElement::style(&self.iframe);
            for (property, px) in [("left", rect.x), ("top", rect.y), ("width", rect.width.max(0.0)), ("height", rect.height.max(0.0))] {
                set(&style, property, &format!("{px}px"))?;
            }
            self.rect = Some(rect);
            self.update_clip()?;
            self.update_visibility()
        }

        /// Clip the page around `holes`, the host's own overlays in page pixels (its menus,
        /// dialogs and tooltips, drawn below the `iframe`), so they show; and, while the host
        /// shows a modal dialog, give the page no pointer (`interactive: false`).
        pub fn clip(&mut self, holes: &[PageRect], interactive: bool) -> Result<()> {
            if interactive != self.interactive {
                self.interactive = interactive;
                self.update_pointer()?;
            }
            if holes != self.holes.as_slice() {
                self.holes = holes.to_vec();
                self.update_clip()?;
            }
            Ok(())
        }

        /// Veil or unveil the page: veiled, it is placed and draws, but shows nothing and takes
        /// no pointer (a host waiting for its first frame before it shows it).
        pub fn veil(&mut self, veiled: bool) -> Result<()> {
            if veiled != self.veiled {
                self.veiled = veiled;
                set(&HtmlElement::style(&self.iframe), "opacity", if veiled { "0" } else { "1" })?;
                self.update_pointer()?;
            }
            Ok(())
        }

        fn update_pointer(&self) -> Result<()> {
            set(&HtmlElement::style(&self.iframe), "pointer-events", if self.interactive && !self.veiled { "auto" } else { "none" })
        }

        fn update_clip(&self) -> Result<()> {
            let path = self.rect.and_then(|rect| clip_path(rect, &self.holes));
            set(&HtmlElement::style(&self.iframe), "clip-path", path.as_deref().unwrap_or("none"))
        }

        /// Show or hide the guest. Hidden, the `iframe` stays in the page (`visibility: hidden`),
        /// so the guest's page keeps running; removing it would end the page.
        pub fn show(&mut self, shown: bool) -> Result<()> {
            if self.shown != shown {
                self.shown = shown;
                self.update_visibility()?;
            }
            Ok(())
        }

        /// Visible only when shown and placed, so the page never shows at a size nobody chose.
        fn update_visibility(&self) -> Result<()> {
            let visible = self.shown && self.rect.is_some();
            set(&HtmlElement::style(&self.iframe), "visibility", if visible { "visible" } else { "hidden" })
        }

        /// The guest page's origin, the only one the bootstrap is posted to.
        pub fn origin(&self) -> &Origin {
            &self.origin
        }

        /// The guest page's window.
        pub fn window(&self) -> Result<Window> {
            self.iframe.content_window().ok_or_else(|| Error("the frame has no window".to_owned()))
        }
    }

    fn set(style: &CssStyleDeclaration, property: &str, value: &str) -> Result<()> {
        style.set_property(property, value).map_err(|e| js_error("style", e))
    }

    impl Drop for GuestFrame {
        fn drop(&mut self) {
            self.iframe.remove();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f64, y: f64, width: f64, height: f64) -> PageRect {
        PageRect { x, y, width, height }
    }

    /// The page shows everywhere but under the host's overlays: overlapping overlays make one hole
    /// of disjoint rectangles (the even-odd rule would show the page where two holes overlap), and
    /// an overlay off the frame makes none.
    #[test]
    fn the_clip_cuts_one_hole_for_overlapping_overlays() {
        let frame = rect(100.0, 50.0, 400.0, 300.0);
        assert_eq!(clip_path(frame, &[]), None);
        assert_eq!(clip_path(frame, &[rect(0.0, 0.0, 90.0, 40.0)]), None, "off the frame");
        assert_eq!(
            clip_path(frame, &[rect(80.0, 40.0, 60.0, 30.0)]).as_deref(),
            Some(r#"path(evenodd, "M0 0H400V300H0ZM0 0H40V20H0Z")"#),
            "cut to the frame"
        );
        // A menu and its submenu overlapping it: an L-shaped hole, three disjoint rectangles.
        let menu = rect(100.0, 50.0, 100.0, 100.0);
        let submenu = rect(150.0, 100.0, 100.0, 100.0);
        assert_eq!(
            clip_path(frame, &[menu, submenu]).as_deref(),
            Some(r#"path(evenodd, "M0 0H400V300H0ZM0 0H100V50H0ZM0 50H150V100H0ZM50 100H150V150H50Z")"#)
        );
    }
}
