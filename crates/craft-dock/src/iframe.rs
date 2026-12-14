//! Feature `iframe`, the host's presentation on the web (docs/docking-protocol.md, "Web: the
//! iframe", "Size and visibility"): the guest's own page in an `iframe` the host places over the
//! panel. The browser composites the page and gives it its input; the host only moves, sizes, shows
//! and hides it.

use wasm_bindgen::JsCast as _;
use web_sys::{Element, HtmlElement, HtmlIFrameElement, Window};

use wasm_bindgen::JsValue;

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

/// A rectangle of the host's page in CSS pixels, from its top left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// The guest's `iframe` in the host's page. It starts hidden; dropping it removes the `iframe`,
/// which ends the guest's page.
pub struct GuestFrame {
    iframe: HtmlIFrameElement,
    origin: Origin,
    shown: bool,
    rect: Option<PageRect>,
}

impl GuestFrame {
    /// Load the guest page at `url` in a new `iframe` in `parent`, an element that fills the host
    /// page from its top left (its `body`). `title` names the frame to assistive technology.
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
            style.set_property(property, value).map_err(|e| js_error("style", e))?;
        }
        iframe.set_src(url);
        parent.append_child(&iframe).map_err(|e| js_error("appendChild", e))?;
        Ok(GuestFrame { iframe, origin, shown: false, rect: None })
    }

    /// Place the `iframe` over `rect` of the page; the guest's page resizes with it.
    pub fn place(&mut self, rect: PageRect) -> Result<()> {
        if self.rect == Some(rect) {
            return Ok(());
        }
        let style = HtmlElement::style(&self.iframe);
        for (property, px) in [("left", rect.x), ("top", rect.y), ("width", rect.width.max(0.0)), ("height", rect.height.max(0.0))] {
            style.set_property(property, &format!("{px}px")).map_err(|e| js_error("style", e))?;
        }
        self.rect = Some(rect);
        self.update_visibility()
    }

    /// Show or hide the guest. Hidden, the `iframe` stays in the page (`visibility: hidden`), so
    /// the guest's page keeps running; removing it would end the page.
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
        HtmlElement::style(&self.iframe).set_property("visibility", if visible { "visible" } else { "hidden" }).map_err(|e| js_error("style", e))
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

impl Drop for GuestFrame {
    fn drop(&mut self) {
        self.iframe.remove();
    }
}
