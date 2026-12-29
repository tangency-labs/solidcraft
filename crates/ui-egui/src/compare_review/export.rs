//! Save the comparison and its current preview together. No window screenshot or design file.

use std::fmt::Write as _;
use std::io::{self, ErrorKind};
use std::path::Path;

use egui::ColorImage;
use solidcraft_engine::CompareReview;
use solidcraft_engine::io::safe_write::{create_atomic, write_atomic_no_follow};
use solidcraft_engine::io::vfs;
use solidcraft_engine::schema::compare::{CompareSide, MeasuredBy};

use super::{number, preview::Preview};
use crate::SolveApp;

pub(super) fn save(app: &mut SolveApp, ctx: &egui::Context, review: &CompareReview, image: &ColorImage, view: &Preview) {
    // Freeze both halves before the asynchronous picker. Cancel discards them without encoding.
    let page = Page::new(review, view);
    let image = image.clone();
    #[cfg(not(target_arch = "wasm32"))]
    let wake = ctx.clone();
    #[cfg(target_arch = "wasm32")]
    let _ = ctx;
    app.pick_save("comparison.html", &["html"], move |app, path| {
        let Some(path) = path else { return };
        let access = vfs::ThreadContext::current();
        let work = move || {
            let png = solidcraft_control_egui::screenshot::encode(&image, "view.png")?;
            access.run(|| page.write(&path, &png)).map_err(|e| e.to_string())?;
            Ok(path)
        };
        #[cfg(target_arch = "wasm32")]
        finished(app, work());
        #[cfg(not(target_arch = "wasm32"))]
        {
            use crate::starting::{Poll, Worker};
            let worker = match Worker::spawn("compare-export", wake, work) {
                Ok(worker) => worker,
                Err(error) => return finished(app, Err(error.to_string())),
            };
            let result = std::future::poll_fn(move |_| match worker.poll() {
                Poll::Running => std::task::Poll::Pending,
                Poll::Done(result) => std::task::Poll::Ready(result),
                Poll::Failed => std::task::Poll::Ready(Err(tr!("compare.export.stopped").to_owned())),
            });
            app.begin_file_task(result, finished);
        }
    });
}

fn finished(app: &mut SolveApp, result: Result<String, String>) {
    match result {
        Ok(path) => app.set_localized_status(tr!("ui.saved_to", path = crate::display_user_path(&path)), false),
        Err(error) => app.set_localized_status(tr!("compare.export.failed", error = &crate::i18n::tr_diagnostic(&error)), true),
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

// Browsers lay out right-to-left text themselves. Give them the catalog's reading order.
macro_rules! label {
    ($id:literal) => {
        escape(solidcraft_ui_text::locale().reading($id).unwrap_or_else(|| tr!($id)))
    };
}

struct Page {
    header: String,
    table: String,
}

impl Page {
    fn new(review: &CompareReview, view: &Preview) -> Self {
        let report = &review.report;
        let title = label!("cmd.inspect_compare");
        let mut header = format!(
            r#"<!doctype html><html lang="{}"><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src 'self' file:; style-src 'unsafe-inline'">
<title>{title} — SolidCraft</title>
<style>
body{{font:1rem/1.45 system-ui,sans-serif;max-width:70rem;margin:2rem auto;padding:0 1rem;overflow-wrap:anywhere}}
img,table{{width:100%}} table{{border-collapse:collapse;font-variant-numeric:tabular-nums}}
th,td{{text-align:start;border-bottom:1px solid;padding:.45rem}} tr,img{{break-inside:avoid}}
</style><body><h1>{title}</h1>"#,
            escape(solidcraft_ui_text::language())
        );
        for (role, body, samples) in [
            (label!("compare.original"), &report.a, report.deviation.a_to_b.points),
            (label!("compare.revised"), &report.b, report.deviation.b_to_a.points),
        ] {
            let name = escape(body.get("name").and_then(|v| v.as_str()).unwrap_or_default());
            let _ = write!(header, "<div><b>{role}</b> <bdi>{name}</bdi> · {} {samples}</div>", label!("ui.details_samples"));
        }
        let _ = write!(
            header,
            "<p>{} {} · {} {} mm · {} {} mm · {} {}</p>",
            label!("compare.tolerance"),
            report.tolerance_mm,
            label!("compare.export.spacing"),
            report.sampling.spacing_mm,
            label!("compare.export.chord"),
            report.sampling.chord_mm,
            label!("compare.export.net"),
            report.difference.volume_mm3.map(number).unwrap_or_else(|| label!("compare.unmeasured"))
        );
        let layout = if view.split { label!("compare.export.split") } else { label!("compare.overlay") };
        let _ = write!(header, "<div>{layout} · {} {:.0}%", label!("compare.opacity"), view.opacity * 100.0);
        let tokens = solidcraft_theme::Tokens::get();
        let selected = report.regions.iter().find(|r| Some(r.index) == view.selected).map(|r| r.side);
        for (name, visible, color) in [
            (label!("compare.added"), view.added && !matches!(selected, Some(CompareSide::OnlyInA)), tokens.sel_face_kept),
            (label!("compare.removed"), view.removed && !matches!(selected, Some(CompareSide::OnlyInB)), tokens.error),
        ] {
            let [r, g, b, _] = color.to_array();
            let status = if visible { label!("prefs.origin_display_shown") } else { label!("prefs.origin_display_hidden") };
            let _ = write!(header, r#" · <span style="color:rgb({r},{g},{b})">■</span> {name} ({status})"#);
        }
        if let Some(index) = view.selected {
            let _ = write!(header, " · {} {index}", label!("compare.region"));
        }
        let _ = write!(header, r#"</div><img alt="{title}" src=""#);

        // The table always includes all listed regions, even when the picture isolates one.
        let mut table = String::new();
        if review.regions.iter().any(|r| !r.exact) {
            let _ = write!(table, "<p>{}</p>", label!("compare.highlights"));
        }
        table.push_str("<table><thead><tr>");
        for heading in [
            label!("compare.region"),
            label!("Material"),
            label!("compare.volume"),
            label!("compare.method"),
            label!("compare.deviation"),
            label!("compare.location"),
        ] {
            let _ = write!(table, "<th>{heading}</th>");
        }
        table.push_str("</tr></thead><tbody>");
        for region in &report.regions {
            let side = match region.side {
                CompareSide::OnlyInA => label!("compare.removed"),
                CompareSide::OnlyInB => label!("compare.added"),
            };
            let method = match region.measured_by {
                MeasuredBy::Boolean => label!("compare.measured"),
                MeasuredBy::Sampled => label!("compare.estimated"),
                MeasuredBy::NotMeasured => label!("compare.unmeasured"),
            };
            let where_mm = region.center.unwrap_or(region.at).map(number).join(", ");
            let volume = region.volume_mm3.map(number).unwrap_or_else(|| "—".to_owned());
            let _ = write!(table, "<tr><th>{}</th><td>{side}</td><td>{volume}</td><td>{method}", region.index);
            if let Some(reason) = &region.not_measured {
                let _ = write!(table, "<br>{}", escape(reason));
            }
            let _ = write!(table, "</td><td>{}</td><td>{where_mm}</td></tr>", number(region.max_deviation_mm));
        }
        table.push_str("</tbody></table>");
        if report.identical {
            let _ = write!(table, "<p>{}</p>", label!("compare.match"));
        }
        if report.unlisted_regions > 0 {
            let _ = write!(table, "<p>{} {}</p>", label!("compare.export.omitted"), report.unlisted_regions);
        }
        for warning in report.warnings.iter().chain(&report.param_warnings) {
            let _ = write!(table, "<p><strong>{}</strong> {}</p>", label!("compare.export.warning"), escape(warning));
        }
        table.push_str("</body></html>");
        Self { header, table }
    }

    fn write(mut self, path: &str, png: &[u8]) -> io::Result<()> {
        vfs::check_write(path)?;
        let report = Path::new(path);
        let stem = report.file_stem().and_then(|s| s.to_str()).ok_or(ErrorKind::InvalidInput)?;
        // The picker authorizes replacing the report only. Never replace a neighbouring
        // picture, even on a repeat export or when another writer takes the name.
        for n in 0..1000 {
            let name = if n == 0 { format!("{stem}.png") } else { format!("{stem}-{n}.png") };
            if report.file_name().and_then(|f| f.to_str()).is_some_and(|f| f.eq_ignore_ascii_case(&name)) {
                continue;
            }
            let image = report.with_file_name(&name);
            let image_path = image.to_string_lossy();
            vfs::check_write(&image_path)?;
            if vfs::exists(&image_path) {
                continue;
            }
            match create_atomic(&image, png) {
                Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                result => result?,
            }
            // One relative URL segment, including when a file name contains #, % or quotes.
            for byte in name.bytes() {
                if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
                    self.header.push(char::from(byte));
                } else {
                    let _ = write!(self.header, "%{byte:02X}");
                }
            }
            self.header.push_str("\">");
            self.header.push_str(&self.table);
            let result = write_atomic_no_follow(report, self.header.as_bytes());
            if result.is_err() {
                let _ = vfs::remove(&image_path);
            }
            return result;
        }
        Err(ErrorKind::AlreadyExists.into())
    }
}

#[cfg(all(test, feature = "solidcore", not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn save_freezes_the_review_escapes_text_and_links_the_preview() {
        let mut h = crate::scenario::Harness::new();
        for (name, height) in [("A", 2), ("B", 3)] {
            h.app.session.execute("solid.box", &json!({"body_name": name, "length": 10, "width": 4, "height": height})).unwrap();
        }
        let mut review = h.app.session.compare_review("A", "B", 0.01).unwrap();
        review.report.a.insert("name".into(), json!("A & <script>"));
        review.report.warnings.push("</p><script>test</script>".into());
        review.report.unlisted_regions = 4;
        let mut view = Preview::default();
        let image = ColorImage::new([2, 1], vec![egui::Color32::WHITE, egui::Color32::BLACK]);
        let undo = h.app.session.undo.len();
        let path = h.dir.join("comparison.html");
        let slot = crate::picker_test_support::Slot::default();
        crate::picker_test_support::save(&mut h.app, &slot);
        save(&mut h.app, &h.ctx, &review, &image, &view);
        *slot.borrow_mut() = Some(None);
        crate::file_picker::tick(&mut h.app, &h.ctx);
        assert!(!h.app.file_picker_busy() && !path.exists() && !path.with_extension("png").exists());

        view.split = true;
        save(&mut h.app, &h.ctx, &review, &image, &view);
        review.report.regions.clear();
        *slot.borrow_mut() = Some(Some(path.to_string_lossy().into_owned()));
        let began = std::time::Instant::now();
        while h.app.file_picker_busy() {
            crate::file_picker::tick(&mut h.app, &h.ctx);
            assert!(began.elapsed().as_secs() < 10, "the report export did not finish");
            std::thread::yield_now();
        }
        let html = std::fs::read_to_string(&path).unwrap();
        assert!(html.contains("A &amp; &lt;script&gt;") && html.contains("&lt;/p&gt;&lt;script&gt;test") && !html.contains("<script>"));
        assert!(html.contains(&label!("compare.export.split")) && html.contains(&format!("{} 4", label!("compare.export.omitted"))));
        assert!(html.contains(&format!("<td>{}</td>", label!("compare.added"))) && html.contains(&format!("<td>{}</td>", number(40.0))));
        assert!(html.contains(r#"src="comparison.png""#) && html.contains("img-src 'self' file:;"));
        assert!(!html.contains("data:") && !html.contains("base64"));
        let png = std::fs::read(path.with_extension("png")).unwrap();
        assert_eq!(image::load_from_memory(&png).unwrap().to_rgba8().as_raw(), &[255, 255, 255, 255, 0, 0, 0, 255]);
        assert_eq!(h.app.session.undo.len(), undo);
    }

    #[test]
    fn report_links_a_safe_relative_name_and_preserves_existing_images() {
        let h = crate::scenario::Harness::new();
        let report = h.dir.join("part #2% & é.html");
        let existing = report.with_extension("png");
        std::fs::write(&existing, b"existing").unwrap();
        let page = || Page { header: "src=\"".into(), table: String::new() };
        page().write(report.to_str().unwrap(), b"new").unwrap();
        assert_eq!(std::fs::read(existing).unwrap(), b"existing");
        assert_eq!(std::fs::read(h.dir.join("part #2% & é-1.png")).unwrap(), b"new");
        assert_eq!(std::fs::read_to_string(report).unwrap(), "src=\"part%20%232%25%20%26%20%C3%A9-1.png\">");

        let blocked = h.dir.join("folder.html");
        std::fs::create_dir(&blocked).unwrap();
        assert!(page().write(blocked.to_str().unwrap(), b"new").is_err());
        assert!(!blocked.with_extension("png").exists());
    }
}
