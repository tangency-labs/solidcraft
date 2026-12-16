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
    pub(crate) fn right(&self) -> f64 {
        self.x + self.width
    }

    pub(crate) fn bottom(&self) -> f64 {
        self.y + self.height
    }

    /// The smallest rectangle holding both.
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn union(self, other: PageRect) -> PageRect {
        let (x, y) = (self.x.min(other.x), self.y.min(other.y));
        PageRect { x, y, width: self.right().max(other.right()) - x, height: self.bottom().max(other.bottom()) - y }
    }

    /// `[x, y, width, height]` in CSS pixels.
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn of([x, y, width, height]: [f32; 4]) -> PageRect {
        PageRect { x: x.into(), y: y.into(), width: width.into(), height: height.into() }
    }
}

/// A rectangle of the guest's page the host shows (its panel, a placed part, that part's popups),
/// less the host's own layers drawn above it there (`holes`: its cards, menus and tooltips), in
/// page pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    pub rect: PageRect,
    pub holes: Vec<PageRect>,
}

/// The CSS `clip-path` that shows the `iframe` placed at `frame` only where one of `shown` shows
/// it: the union of each rectangle less its holes, cut into rectangles that do not overlap along
/// the edges of every rectangle and hole. `None`: it shows the whole frame.
pub fn clip_path(frame: PageRect, shown: &[Shown]) -> Option<String> {
    // Everything in the frame's own coordinates, cut to it.
    let cut = |r: &PageRect| {
        let c =
            [(r.x - frame.x).max(0.0), (r.y - frame.y).max(0.0), (r.right() - frame.x).min(frame.width), (r.bottom() - frame.y).min(frame.height)];
        (c[2] > c[0] && c[3] > c[1]).then_some(c)
    };
    let shown: Vec<([f64; 4], Vec<[f64; 4]>)> =
        shown.iter().filter_map(|s| cut(&s.rect).map(|rect| (rect, s.holes.iter().filter_map(cut).collect()))).collect();
    let edges = |a: usize, b: usize, end: f64| {
        let mut v: Vec<f64> =
            shown.iter().flat_map(|(rect, holes)| std::iter::once(rect).chain(holes)).flat_map(|r| [r[a], r[b]]).chain([0.0, end]).collect();
        v.sort_by(f64::total_cmp);
        v.dedup();
        v
    };
    let (xs, ys) = (edges(0, 2, frame.width), edges(1, 3, frame.height));
    let inside = |r: &[f64; 4], x: f64, y: f64| r[0] <= x && x < r[2] && r[1] <= y && y < r[3];
    let visible = |x: f64, y: f64| shown.iter().any(|(rect, holes)| inside(rect, x, y) && !holes.iter().any(|h| inside(h, x, y)));
    let (mut path, mut whole) = (String::new(), true);
    for row in ys.windows(2) {
        let (y0, y1) = (row[0], row[1]);
        // Each run of visible cells along the row is one rectangle.
        let mut run: Option<f64> = None;
        for column in xs.windows(2) {
            let x0 = column[0];
            let seen = visible(x0, y0);
            whole &= seen;
            match (seen, run) {
                (true, None) => run = Some(x0),
                (false, Some(start)) => {
                    path.push_str(&format!("M{start} {y0}H{x0}V{y1}H{start}Z"));
                    run = None;
                }
                _ => {}
            }
        }
        if let Some(start) = run {
            path.push_str(&format!("M{start} {y0}H{x1}V{y1}H{start}Z", x1 = frame.width));
        }
    }
    if whole {
        return None;
    }
    // Nothing shown: an inset past the middle leaves nothing of the frame.
    Some(if path.is_empty() { "inset(50%)".to_owned() } else { format!("path(\"{path}\")") })
}

#[cfg(target_arch = "wasm32")]
mod page {
    use wasm_bindgen::JsCast as _;
    use wasm_bindgen::JsValue;
    use web_sys::{CssStyleDeclaration, Element, HtmlElement, HtmlIFrameElement, Window};

    use super::{PageRect, Shown, clip_path};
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
        /// Where the host shows the page, and whether it takes the pointer.
        shown_at: Vec<Shown>,
        interactive: bool,
        /// Placed and drawing, but not shown yet: transparent and taking no pointer. A browser
        /// keeps drawing a transparent page, where a hidden one stops.
        veiled: bool,
    }

    impl GuestFrame {
        /// Load the guest page at `url` in a new `iframe` in `parent`, an element that fills the
        /// host page from its top left (its `body`). `title` names the frame to assistive
        /// technology.
        /// `name` names the frame's window (a page a session moves to:
        /// [`crate::session::web::MOVE_TARGET`]).
        pub fn open(parent: &Element, url: &str, title: &str, name: Option<&str>) -> Result<GuestFrame> {
            let origin = Origin::of_url(url).map_err(|e| Error(e.to_string()))?;
            let document = parent.owner_document().ok_or_else(|| Error("the page has no document".to_owned()))?;
            let iframe: HtmlIFrameElement = document
                .create_element("iframe")
                .map_err(|e| js_error("createElement", e))?
                .dyn_into()
                .map_err(|_| Error("an iframe element that is not one".to_owned()))?;
            iframe.set_title(title);
            if let Some(name) = name {
                iframe.set_name(name);
            }
            iframe.set_attribute("sandbox", SANDBOX).map_err(|e| js_error("setAttribute", e))?;
            iframe.set_attribute("allow", ALLOW).map_err(|e| js_error("setAttribute", e))?;
            let style = HtmlElement::style(&iframe);
            for (property, value) in [("position", "absolute"), ("border", "0"), ("margin", "0"), ("padding", "0"), ("visibility", "hidden")] {
                set(&style, property, value)?;
            }
            iframe.set_src(url);
            parent.append_child(&iframe).map_err(|e| js_error("appendChild", e))?;
            Ok(GuestFrame { iframe, url: url.to_owned(), origin, shown: false, rect: None, shown_at: Vec::new(), interactive: true, veiled: false })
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

        /// Clip the page to where the host shows it (`shown`, in page pixels: its panel and placed
        /// parts less the host's own layers over each, which the host draws below the `iframe`);
        /// and, while the host shows a modal dialog, give the page no pointer (`interactive: false`).
        pub fn clip(&mut self, shown: &[Shown], interactive: bool) -> Result<()> {
            if interactive != self.interactive {
                self.interactive = interactive;
                self.update_pointer()?;
            }
            if shown != self.shown_at.as_slice() {
                self.shown_at = shown.to_vec();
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
            let path = self.rect.and_then(|rect| clip_path(rect, &self.shown_at));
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

    fn shown(rect: PageRect, holes: &[PageRect]) -> Shown {
        Shown { rect, holes: holes.to_vec() }
    }

    /// The page shows where the panel shows, less the host's layers over it: overlapping layers
    /// make one hole of disjoint rectangles, and a layer off the frame makes none.
    #[test]
    fn the_clip_cuts_one_hole_for_overlapping_overlays() {
        let frame = rect(100.0, 50.0, 400.0, 300.0);
        assert_eq!(clip_path(frame, &[shown(frame, &[])]), None);
        assert_eq!(clip_path(frame, &[shown(frame, &[rect(0.0, 0.0, 90.0, 40.0)])]), None, "off the frame");
        assert_eq!(
            clip_path(frame, &[shown(frame, &[rect(80.0, 40.0, 60.0, 30.0)])]).as_deref(),
            Some(r#"path("M40 0H400V20H40ZM0 20H400V300H0Z")"#),
            "cut to the frame"
        );
        // A menu and its submenu overlapping it: an L-shaped hole.
        let (menu, submenu) = (rect(100.0, 50.0, 100.0, 100.0), rect(150.0, 100.0, 100.0, 100.0));
        assert_eq!(
            clip_path(frame, &[shown(frame, &[menu, submenu])]).as_deref(),
            Some(r#"path("M100 0H400V50H100ZM150 50H400V100H150ZM0 100H50V150H0ZM150 100H400V150H150ZM0 150H400V300H0Z")"#)
        );
    }

    /// A placed part shows over the host's card it lies on (a hole of the panel's), but not under
    /// the host's menu drawn above the part; with nothing shown, nothing of the page shows.
    #[test]
    fn a_placed_part_shows_through_the_card_it_lies_on() {
        let frame = rect(0.0, 0.0, 400.0, 300.0);
        let (card, part, menu) = (rect(0.0, 0.0, 400.0, 100.0), rect(10.0, 10.0, 300.0, 80.0), rect(200.0, 50.0, 100.0, 100.0));
        assert_eq!(
            clip_path(frame, &[shown(frame, &[card, menu]), shown(part, &[menu])]).as_deref(),
            Some(r#"path("M10 10H310V50H10ZM10 50H200V90H10ZM300 50H310V90H300ZM0 100H200V150H0ZM300 100H400V150H300ZM0 150H400V300H0Z")"#)
        );
        assert_eq!(clip_path(frame, &[]).as_deref(), Some("inset(50%)"));
    }
}
