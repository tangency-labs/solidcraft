//! Opt-in WebHID descriptor discovery. No device is opened and no reports are read or written.
use serde::Deserialize;
use solidcraft_ui_egui::pen_detection::Capabilities;
use std::collections::BTreeMap;

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Collection {
    usage_page: u16,
    usage: u16,
    children: Vec<Collection>,
    input_reports: Vec<Report>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Report {
    report_id: u8,
    items: Vec<Item>,
}

#[derive(Default, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(default, rename_all = "camelCase")]
struct Item {
    is_constant: bool,
    is_range: bool,
    usages: Vec<u32>,
    usage_minimum: u32,
    usage_maximum: u32,
}

impl Item {
    fn has(&self, usage: u16) -> bool {
        let usage = (0x0D_u32 << 16) | u32::from(usage);
        !self.is_constant
            && (if self.is_range {
                (self.usage_minimum..=self.usage_maximum).contains(&usage) && self.usage_minimum >> 16 == 0x0D && self.usage_maximum >> 16 == 0x0D
            } else {
                self.usages.contains(&usage)
            })
    }
}

/// WebHID exposes parsed descriptor dictionaries, including children and usage ranges.
fn descriptor(text: &str) -> Option<Capabilities> {
    if text.len() > 262_144 {
        return None;
    }
    let collections: Vec<Collection> = serde_json::from_str(text).ok()?;
    let mut caps = Capabilities::default();
    let mut found = false;
    let mut pending: Vec<_> = collections.iter().map(|c| (c, false)).collect();
    let mut visited = 0;
    while let Some((collection, parent_pen)) = pending.pop() {
        visited += 1;
        if visited > 1024 {
            return None;
        }
        let pen = match (collection.usage_page, collection.usage) {
            // Touchscreen, touchpad, puck and finger collections are not pen capabilities,
            // even when nested under a shared digitizer collection.
            (0x0D, 0x04 | 0x05 | 0x21 | 0x22) | (0xFF00..=0xFFFF, _) => false,
            (0x0D, 0x01 | 0x02 | 0x20) => true,
            _ => parent_pen,
        };
        if pen {
            // Ancestor reports include child items. Subtract each immediate child's
            // multiset so identical fields declared here still count once per occurrence.
            let mut child_items = BTreeMap::<(u8, &Item), usize>::new();
            for report in collection.children.iter().flat_map(|child| &child.input_reports) {
                for item in &report.items {
                    *child_items.entry((report.report_id, item)).or_default() += 1;
                }
            }
            for report in &collection.input_reports {
                for item in &report.items {
                    if let Some(copies) = child_items.get_mut(&(report.report_id, item))
                        && *copies > 0
                    {
                        *copies -= 1;
                        continue;
                    }
                    caps.barrel |= item.has(0x44);
                    caps.secondary_barrel |= item.has(0x5A);
                    caps.eraser |= item.has(0x45);
                    caps.invert |= item.has(0x3C);
                    caps.in_range |= item.has(0x32);
                    caps.pressure |= item.has(0x30);
                    found |= caps != Capabilities::default();
                }
            }
        }
        pending.extend(collection.children.iter().map(|c| (c, pen)));
    }
    found.then_some(caps)
}

/// The chooser can return several interfaces for one physical device.
fn interface_descriptors(texts: impl IntoIterator<Item = String>) -> Option<Capabilities> {
    let mut caps: Option<Capabilities> = None;
    let mut bytes = 0usize;
    for (index, text) in texts.into_iter().enumerate() {
        bytes = bytes.checked_add(text.len())?;
        if index >= 1024 || bytes > 262_144 {
            return None;
        }
        if let Some(found) = descriptor(&text) {
            let caps = caps.get_or_insert_default();
            caps.barrel |= found.barrel;
            caps.secondary_barrel |= found.secondary_barrel;
            caps.eraser |= found.eraser;
            caps.invert |= found.invert;
            caps.in_range |= found.in_range;
            caps.pressure |= found.pressure;
        }
    }
    caps
}

#[cfg(target_arch = "wasm32")]
pub fn install(app: &mut solidcraft_ui_egui::SolveApp, window: &web_sys::Window, ctx: &egui::Context) {
    use solidcraft_ui_egui::pen_detection::Reply;
    use wasm_bindgen::{JsCast, JsValue};
    let Ok(hid) = js_sys::Reflect::get(window.navigator().as_ref(), &JsValue::from_str("hid")) else { return };
    let Ok(request) = js_sys::Reflect::get(&hid, &JsValue::from_str("requestDevice")) else { return };
    let Some(request) = request.dyn_ref::<js_sys::Function>().cloned() else { return };
    let ctx = ctx.clone();
    app.pen_detector.request = Some(Box::new(move || {
        let (tx, rx) = std::sync::mpsc::channel();
        // Only the digitizer page, never device IDs. The chooser supplies consent each time.
        let options = js_sys::Object::new();
        let filter = js_sys::Object::new();
        let filters = js_sys::Array::new();
        let setup = js_sys::Reflect::set(&filter, &"usagePage".into(), &JsValue::from_f64(13.0)).and_then(|_| {
            filters.push(&filter);
            js_sys::Reflect::set(&options, &"filters".into(), &filters)
        });
        let promise = setup.and_then(|_| request.call1(&hid, &options)).and_then(|v| v.dyn_into::<js_sys::Promise>());
        let Ok(promise) = promise else {
            let _ = tx.send(Reply::Unavailable);
            return rx;
        };
        let ctx = ctx.clone();
        wasm_bindgen_futures::spawn_local(async move {
            let reply = match wasm_bindgen_futures::JsFuture::from(promise).await {
                Ok(devices) => {
                    let devices = js_sys::Array::from(&devices);
                    if devices.length() == 0 {
                        Reply::Cancelled
                    } else {
                        let caps = interface_descriptors(devices.iter().filter_map(|device| {
                            js_sys::Reflect::get(&device, &"collections".into())
                                .ok()
                                .and_then(|c| js_sys::JSON::stringify(&c).ok())
                                .and_then(|s| s.as_string())
                        }));
                        caps.map_or(Reply::Unavailable, Reply::Found)
                    }
                }
                Err(_) => Reply::Unavailable,
            };
            let _ = tx.send(reply);
            ctx.request_repaint();
        });
        rx
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptor_finds_unpressed_pen_buttons_and_axes_in_children() {
        let caps = descriptor(r#"[{"usagePage":13,"usage":2,"children":[{"usagePage":13,"usage":32,"inputReports":[{"items":[{"usages":[852036,852058,852037,852028,852018,852016]}]}]}]}]"#).unwrap();
        assert_eq!(caps, Capabilities { barrel: true, secondary_barrel: true, eraser: true, invert: true, in_range: true, pressure: true });
    }

    #[test]
    fn shared_digitizer_does_not_assign_finger_or_puck_axes_to_a_pen() {
        // WebHID repeats each child's items in the ancestor's reports.
        let caps = descriptor(r#"[{"usagePage":13,"usage":1,"inputReports":[{"reportId":7,"items":[{"usages":[852016]},{"usages":[852018]},{"usages":[852028]},{"usages":[852036]}]}],"children":[{"usagePage":13,"usage":34,"inputReports":[{"reportId":7,"items":[{"usages":[852016]}]}]},{"usagePage":13,"usage":33,"inputReports":[{"reportId":7,"items":[{"usages":[852018]}]}]},{"usagePage":65280,"usage":1,"inputReports":[{"reportId":7,"items":[{"usages":[852028]}]}]},{"usagePage":13,"usage":32,"inputReports":[{"reportId":7,"items":[{"usages":[852036]}]}]}]}]"#).unwrap();
        assert_eq!(caps, Capabilities { barrel: true, ..Default::default() });
        assert_eq!(descriptor(r#"[{"usagePage":13,"usage":33,"inputReports":[{"items":[{"usages":[852018]}]}]}]"#), None);
    }

    #[test]
    fn subtracting_child_copies_preserves_identical_direct_pen_fields() {
        let caps = descriptor(r#"[{"usagePage":13,"usage":2,"inputReports":[{"reportId":7,"items":[{"usages":[852016]},{"usages":[852016]},{"usages":[852036]}]}],"children":[{"usagePage":13,"usage":34,"inputReports":[{"reportId":7,"items":[{"usages":[852016]}]}]},{"usagePage":13,"usage":32,"inputReports":[{"reportId":7,"items":[{"usages":[852036]}]}]}]}]"#).unwrap();
        assert_eq!(caps, Capabilities { barrel: true, pressure: true, ..Default::default() });
    }

    #[test]
    fn all_selected_interfaces_contribute_pen_capabilities_with_one_size_budget() {
        let touch = r#"[{"usagePage":13,"usage":4,"inputReports":[{"items":[{"usages":[852016]}]}]}]"#;
        let barrel = r#"[{"usagePage":13,"usage":2,"inputReports":[{"items":[{"usages":[852036]}]}]}]"#;
        let secondary = r#"[{"usagePage":13,"usage":2,"inputReports":[{"items":[{"usages":[852058,852037]}]}]}]"#;
        assert_eq!(descriptor(touch), None, "the first interface alone has no pen capabilities");
        assert_eq!(
            interface_descriptors([touch.to_owned(), barrel.to_owned(), secondary.to_owned()]),
            Some(Capabilities { barrel: true, secondary_barrel: true, eraser: true, ..Default::default() })
        );
        assert_eq!(interface_descriptors([barrel.to_owned(), " ".repeat(262_144)]), None);
        assert_eq!(interface_descriptors(std::iter::once(barrel.to_owned()).chain(std::iter::repeat_n("[]".to_owned(), 1024))), None);
    }

    #[test]
    fn descriptor_handles_ranges_but_ignores_padding_touch_and_vendor_usages() {
        let caps = descriptor(r#"[{"usagePage":13,"usage":1,"inputReports":[{"items":[{"isRange":true,"usageMinimum":852036,"usageMaximum":852037},{"isConstant":true,"usages":[852058]},{"usages":[4294901850]}]}]},{"usagePage":13,"usage":4,"inputReports":[{"items":[{"usages":[852058]}]}]}]"#).unwrap();
        assert!(caps.barrel && caps.eraser);
        assert!(!caps.secondary_barrel);
        assert_eq!(descriptor("[]"), None);
        assert_eq!(descriptor("bad"), None);
        assert_eq!(descriptor(&" ".repeat(262_145)), None);
    }
}
