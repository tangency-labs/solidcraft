use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use super::web::{self, Ask, Fetch, Fetched, Outcome, Trouble};
use super::web_link::{self, parse, pasted};

const LINK: &str = "solidcraft://open?url=https%3A%2F%2Ffiles.example.com%3A8443%2Fparts%2FMotor%20Mount.sc%3Fraw%3D1";

#[test]
fn good_addresses_parse() {
    // `%20` in the link is a space, which no address holds, so the address's own escape is
    // escaped again.
    assert_eq!(parse(LINK), None);
    let design = parse(&LINK.replace("%20", "%2520")).expect("a design's address");
    assert_eq!(design.address.url, "https://files.example.com:8443/parts/Motor%20Mount.sc?raw=1");
    assert_eq!(design.address.site, "files.example.com:8443");
    assert_eq!(design.name, "Motor Mount.sc");
    // The address itself, pasted; the site in lower case, the usual port left out.
    let design = pasted("  HTTPS://Example.COM:443/A/Bracket.SC\n").expect("a pasted address");
    assert_eq!((design.address.url.as_str(), design.address.site.as_str()), ("https://example.com/A/Bracket.SC", "example.com"));
    assert_eq!(design.name, "Bracket.SC");
    for good in [
        "https://192.168.1.20/a.sc",
        "https://[fd00::1]:8443/a.sc",
        "https://nas/a.sc",
        "https://xn--mnchen-3ya.example/a.sc",
        "https://a.example/%E6%9E%B6.sc",
    ] {
        assert!(pasted(good).is_some(), "{good}");
    }
    assert!(pasted("solidcraft://open?url=https%3A%2F%2Fa.example%2Fa.sc").is_some());
}

#[test]
fn bad_addresses_are_refused() {
    let long = std::format!("https://a.example/{}/a.sc", "a".repeat(web_link::MAX_ADDRESS));
    for bad in [
        "",
        "http://a.example/a.sc",
        "file:///home/me/a.sc",
        "ftp://a.example/a.sc",
        "//a.example/a.sc",
        "https://",
        "https:///a.sc",
        "https://a.sc",
        "https://a.example",
        "https://a.example/",
        "https://a.example/a.zip",
        "https://a.example/a.sc/",
        "https://a.example/a.zip?file=a.sc",
        "https://a.example/.sc",
        "https://a.example/a.sc#top",
        "https://user@a.example/a.sc",
        "https://user:word@a.example/a.sc",
        "https://a.example:0/a.sc",
        "https://a.example:99999/a.sc",
        "https://a.example:/a.sc",
        "https://a.example:80x/a.sc",
        "https://a..example/a.sc",
        "https://-a.example/a.sc",
        "https://127.1/a.sc",
        "https://0x7f000001/a.sc",
        "https://[::1/a.sc",
        "https://[nothing]/a.sc",
        "https://münchen.example/a.sc",
        "https://a.example\\b/a.sc",
        "https://a.example/a b.sc",
        "https://a.example/a\n.sc",
        "https://a.example/..%2Fa.sc",
        "https://a.example/a%5Cb.sc",
        "https://a.example/a%00.sc",
        "https://a.example/a%2.sc",
        "https://a.example/a%FF.sc",
        "https://a.example/a%E2%80%AEpiz.sc",
        "https://a.example/NUL.sc",
        "https://a.example/com1.x.sc",
        &long,
    ] {
        assert_eq!(pasted(bad), None, "{bad:?}");
    }
    for bad in [
        "solidcraft://open",
        "solidcraft://open?url=",
        "solidcraft://open?file=https%3A%2F%2Fa.example%2Fa.sc",
        "solidcraft://open?url=https%3A%2F%2Fa.example%2Fa.sc&control=1",
        "solidcraft://open?url=https%3A%2F%2Fa.example%2Fa.sc#x",
        "solidcraft://open?url=http%3A%2F%2Fa.example%2Fa.sc",
        "solidcraft://open/?url=https%3A%2F%2Fa.example%2Fa.sc",
        "solidcraft://open?url=https%3A%2F%2Fa.example%2Fa.sc\" --control 1",
        "SOLIDCRAFT://open?url=https%3A%2F%2Fa.example%2Fa.sc",
        "solidcraft://workshop/model/maker/gears",
    ] {
        assert_eq!(parse(bad), None, "{bad:?}");
    }
    // The cheap check before a link is handed on takes both forms and nothing else.
    assert!(super::looks_like_link(LINK) && super::looks_like_link("solidcraft://workshop/model/maker/gears"));
    for other in ["solidcraft://other?url=x", "https://a.example/a.sc", "/home/me/solidcraft://open?url=a.sc"] {
        assert!(!super::looks_like_link(other), "{other}");
    }
    assert!(!super::looks_like_link(&std::format!("solidcraft://open?url={}", "a".repeat(web_link::MAX_LINK))));
}

/// A host that answers each address with what `answer` gives, and the addresses it was asked for.
fn host(answer: impl Fn(&str) -> Result<Fetched, String> + Send + Sync + 'static) -> (Fetch, Arc<Mutex<Vec<String>>>) {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let log = asked.clone();
    let fetch: Fetch = Arc::new(move |url: &str, to: &Path, progress: &dyn Fn(u64, Option<u64>) -> bool| {
        log.lock().unwrap().push(url.to_string());
        let fetched = answer(url)?;
        if fetched == Fetched::Done {
            for done in [0, 6] {
                if !progress(done, None) {
                    return Err("stopped".into());
                }
                std::fs::write(to, b"design").unwrap();
            }
        }
        Ok(fetched)
    });
    (fetch, asked)
}

/// The question for the design at `url`, as a link asks it.
fn question(url: &str) -> Ask {
    let mut h = crate::scenario::Harness::new();
    h.app.services.web_fetch = Some(host(|_| Ok(Fetched::Done)).0);
    let escaped: String = url.bytes().map(|b| std::format!("%{b:02X}")).collect();
    web::open_link(&mut h.app, &std::format!("solidcraft://open?url={escaped}"));
    h.app.web_open.ask.clone().expect("asked")
}

fn folder() -> std::path::PathBuf {
    super::fresh_dir(&std::env::temp_dir(), "solidcraft-web-test-").unwrap()
}

#[test]
fn a_redirect_stays_on_the_site_or_asks_again() {
    let ask = question("https://a.example/a.sc");
    let dir = folder();
    // Within the site: followed, relative or whole, and the file keeps the name that was shown.
    let (fetch, asked) = host(|url| {
        Ok(match url {
            "https://a.example/a.sc" => Fetched::Redirect("/store/1".into()),
            "https://a.example/store/1" => Fetched::Redirect("https://A.example/store/2?key=x".into()),
            _ => Fetched::Done,
        })
    });
    assert_eq!(web::download(&fetch, &ask, &dir, 100), Ok(Outcome::File(dir.join("a.sc"))));
    assert_eq!(*asked.lock().unwrap(), ["https://a.example/a.sc", "https://a.example/store/1", "https://a.example/store/2?key=x"]);
    // To another site: not asked for, the user is.
    let (fetch, asked) = host(|_| Ok(Fetched::Redirect("https://b.example/x".into())));
    let Ok(Outcome::Elsewhere(next)) = web::download(&fetch, &ask, &dir, 100) else { panic!("another site is asked about") };
    assert_eq!((next.design.address.site.as_str(), next.design.name.as_str(), next.sent_from.as_deref()), ("b.example", "a.sc", Some("a.example")));
    assert_eq!(asked.lock().unwrap().len(), 1);
    // Away from https, and addresses no link may have either.
    for to in ["http://a.example/a.sc", "//b.example/a.sc", "file:///etc/passwd", "https://me@a.example/a.sc", "next.sc", ""] {
        let (fetch, asked) = host(move |_| Ok(Fetched::Redirect(to.into())));
        assert_eq!(web::download(&fetch, &ask, &dir, 100), Err(Trouble::Redirect), "{to}");
        assert_eq!(asked.lock().unwrap().len(), 1, "{to}");
    }
    // Round and round: the first request and five redirects.
    let (fetch, asked) = host(|_| Ok(Fetched::Redirect("/again".into())));
    assert_eq!(web::download(&fetch, &ask, &dir, 100), Err(Trouble::Redirect));
    assert_eq!(asked.lock().unwrap().len(), 1 + usize::from(web::MAX_REDIRECTS));
    // Two sites sending it to each other, agreed to every time, end as well.
    let (fetch, _) = host(|url| Ok(Fetched::Redirect(if url.contains("b.example") { "https://a.example/x" } else { "https://b.example/x" }.into())));
    let (mut ask, mut times) = (ask, 0);
    while let Ok(Outcome::Elsewhere(next)) = web::download(&fetch, &ask, &dir, 100) {
        (ask, times) = (next, times + 1);
    }
    assert_eq!(times, web::MAX_REDIRECTS);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_file_over_the_limit_or_a_failed_download_leaves_nothing() {
    let ask = question("https://a.example/a.sc");
    let dir = folder();
    let (fetch, _) = host(|_| Ok(Fetched::Done));
    // The download is 6 bytes long.
    assert_eq!(web::download(&fetch, &ask, &dir, 5), Err(Trouble::TooLarge(5)));
    assert!(!dir.join("a.sc").exists());
    assert_eq!(web::download(&fetch, &ask, &dir, 6), Ok(Outcome::File(dir.join("a.sc"))));
    let announced: Fetch = Arc::new(
        |_: &str, _: &Path, progress: &dyn Fn(u64, Option<u64>) -> bool| {
            if progress(0, Some(7)) { Ok(Fetched::Done) } else { Err("stopped".into()) }
        },
    );
    assert_eq!(web::download(&announced, &ask, &dir, 6), Err(Trouble::TooLarge(6)), "the announced size is enough");
    let (fetch, _) = host(|_| Err("HTTP 404".into()));
    assert_eq!(web::download(&fetch, &ask, &dir, 6), Err(Trouble::Failed("HTTP 404".into())));
    crate::i18n::install();
    assert_eq!(web::trouble_text("a.sc", &Trouble::Failed("HTTP 404".into())), "a.sc couldn't be downloaded: HTTP 404");
    std::fs::remove_dir_all(&dir).unwrap();
}

fn enter() -> egui::Event {
    egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }
}

/// One frame with the form or the question on it; the texts drawn.
fn frame(app: &mut crate::SolveApp, ctx: &egui::Context, time: f64, events: Vec<egui::Event>) -> String {
    let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 720.0));
    let mut output = ctx.run_ui(egui::RawInput { screen_rect: Some(bounds), time: Some(time), events, ..Default::default() }, |ui| {
        crate::ui_kit::scope(ui, |ui| web::show(app, ui.ctx()));
    });
    output.textures_delta.clear();
    crate::test_support::text_shapes(&output).map(|shape| shape.galley.text().to_owned()).collect::<Vec<_>>().join("\n")
}

/// Nothing is asked of the site until the user says yes, and a key pressed as the question
/// appears doesn't say it. Then the design opens read-only.
#[test]
fn nothing_is_fetched_before_yes_then_the_design_opens_read_only() {
    crate::i18n::install();
    let mut h = crate::scenario::Harness::new();
    let saved = h.dir.join("saved.sc");
    h.app.run("solid.box", serde_json::json!({"corner": [0, 0, 0], "length": 37, "width": 23, "height": 14})).unwrap();
    h.app.run("file.save_as", serde_json::json!({"path": saved.to_string_lossy()})).unwrap();
    let bytes = std::fs::read(&saved).unwrap();
    let fetched = Arc::new(AtomicUsize::new(0));
    let count = fetched.clone();
    h.app.services.web_fetch = Some(Arc::new(move |_: &str, to: &Path, _: &dyn Fn(u64, Option<u64>) -> bool| {
        count.fetch_add(1, Ordering::SeqCst);
        std::fs::write(to, &bytes).map_err(|e| e.to_string())?;
        Ok(Fetched::Done)
    }));
    let ctx = crate::fonts::test_context();
    let link = "solidcraft://open?url=https%3A%2F%2Fparts.example%2Fbracket.sc";
    super::open_link(&mut h.app, &ctx, link);
    let mut text = String::new();
    for i in 0..4 {
        text = frame(&mut h.app, &ctx, f64::from(i) * 0.1, Vec::new());
    }
    for expected in ["bracket.sc", "parts.example", "hasn't checked", "Open", "Cancel"] {
        assert!(text.contains(expected), "{expected} missing in {text}");
    }
    frame(&mut h.app, &ctx, 0.5, vec![enter()]);
    assert!(h.app.web_open.ask.is_some(), "Enter as the question appears answered it");
    // Another link, of either form, waits for this one.
    super::open_link(&mut h.app, &ctx, "solidcraft://open?url=https%3A%2F%2Fother.example%2Fother.sc");
    assert_eq!(h.app.web_open.ask.as_ref().map(|a| a.design.name.as_str()), Some("bracket.sc"));
    assert_eq!(fetched.load(Ordering::SeqCst), 0, "fetched before the answer");
    // Escape cancels and fetches nothing.
    let escape = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    frame(&mut h.app, &ctx, 0.6, vec![escape]);
    assert!(!web::busy(&h.app), "Escape cancels");
    // Asked again and answered.
    super::open_link(&mut h.app, &ctx, link);
    frame(&mut h.app, &ctx, 4.0, Vec::new());
    frame(&mut h.app, &ctx, 5.25, vec![enter()]);
    assert!(h.app.web_open.ask.is_none() && web::busy(&h.app), "the download started");
    for _ in 0..600 {
        h.frames(1);
        if h.app.session.path.as_ref().is_some_and(|p| p.ends_with("bracket.sc")) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(fetched.load(Ordering::SeqCst), 1);
    let path = h.app.session.path.clone().expect("the design opened");
    assert!(path.contains("solidcraft-web-") && path.ends_with("bracket.sc"), "{path:?}");
    assert!(h.app.session.read_only, "a design from the web opens read-only");
}

/// A site's name can be longer than the question is wide, and its end says whose site it is: the
/// whole name shows, on as many lines as it takes.
#[test]
fn the_question_shows_the_whole_name_of_a_site() {
    crate::i18n::install();
    let mut h = crate::scenario::Harness::new();
    h.app.services.web_fetch = Some(host(|_| Ok(Fetched::Done)).0);
    let ctx = crate::fonts::test_context();
    let label = "a".repeat(60);
    let site = std::format!("files.example.com.{label}.{label}.{label}.other.example");
    super::open_link(&mut h.app, &ctx, &std::format!("solidcraft://open?url=https%3A%2F%2F{site}%2Fbracket.sc"));
    let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 560.0));
    for i in 0..4 {
        let input = egui::RawInput { screen_rect: Some(bounds), time: Some(f64::from(i) * 0.1), ..Default::default() };
        let mut output = ctx.run_ui(input, |ui| crate::ui_kit::scope(ui, |ui| web::show(&mut h.app, ui.ctx())));
        output.textures_delta.clear();
        if i < 3 {
            continue;
        }
        let shapes = crate::test_support::text_shapes(&output);
        let shown = shapes.into_iter().find(|shape| shape.galley.text() == site).expect("the site's name");
        assert!(!shown.galley.elided, "the name is cut off");
        assert!(shown.galley.rows.len() > 1, "a name this long takes several lines");
        assert!(bounds.contains_rect(shown.galley.rect.translate(shown.pos.to_vec2())), "the name leaves the window");
    }
}

/// A report being written hides the question. The keys wait their second from when it shows.
#[test]
fn the_question_waits_its_second_after_a_report_hid_it() {
    crate::i18n::install();
    let mut h = crate::scenario::Harness::new();
    h.app.services.web_fetch = Some(host(|_| Ok(Fetched::Done)).0);
    let ctx = crate::fonts::test_context();
    super::open_link(&mut h.app, &ctx, "solidcraft://open?url=https%3A%2F%2Fparts.example%2Fbracket.sc");
    crate::ui_kit::set_input_blocked(true);
    for i in 0..4 {
        frame(&mut h.app, &ctx, f64::from(i), Vec::new());
    }
    crate::ui_kit::set_input_blocked(false);
    assert!(h.app.web_open.ask.is_some() && h.app.web_open.asked_at.is_none());
    for i in 0..4 {
        frame(&mut h.app, &ctx, 5.0 + f64::from(i) * 0.1, Vec::new());
    }
    frame(&mut h.app, &ctx, 5.5, vec![enter()]);
    assert!(h.app.web_open.ask.is_some(), "Enter as the question appears answered it");
    frame(&mut h.app, &ctx, 6.5, vec![enter()]);
    assert!(h.app.web_open.ask.is_none() && web::busy(&h.app), "Enter after a second opens it");
}

/// A link can arrive while the window shows only the view.
#[test]
fn the_question_shows_in_clean_view() {
    crate::i18n::install();
    let mut h = crate::scenario::Harness::new();
    h.app.services.web_fetch = Some(host(|_| Ok(Fetched::Done)).0);
    h.app.run("tab.window.clean", serde_json::json!({"window": 0, "on": true})).unwrap();
    h.frames(2);
    assert!(crate::view_windows::is_clean(&h.app));
    web::open_link(&mut h.app, "solidcraft://open?url=https%3A%2F%2Fparts.example%2Fbracket.sc");
    h.frames(2);
    assert!(h.app.web_open.asked_at.is_some(), "the question did not show");
}

/// The form takes an address and hands it to the same question; without the host's download
/// (the browser, tests) neither is offered.
#[test]
fn open_from_link_asks_the_same_question() {
    crate::i18n::install();
    let mut h = crate::scenario::Harness::new();
    let ctx = crate::fonts::test_context();
    let offered = |app: &crate::SolveApp| crate::toolbar::file_rows(app).iter().any(|row| row.id == "open_link");
    assert!(!offered(&h.app));
    web::start(&mut h.app);
    super::open_link(&mut h.app, &ctx, "solidcraft://open?url=https%3A%2F%2Fparts.example%2Fbracket.sc");
    assert!(!h.app.web_open.asking(), "nothing without the host's download");
    let (fetch, asked) = host(|_| Ok(Fetched::Done));
    h.app.services.web_fetch = Some(fetch);
    assert!(offered(&h.app));
    crate::toolbar::run_file_row(&mut h.app, "open_link");
    for i in 0..4 {
        frame(&mut h.app, &ctx, f64::from(i) * 0.1, Vec::new());
    }
    let text = |t: &str| vec![egui::Event::Text(t.into())];
    frame(&mut h.app, &ctx, 0.5, text("http://parts.example/bracket.sc"));
    let shown = frame(&mut h.app, &ctx, 0.6, vec![enter()]);
    assert!(shown.contains("isn't the https address"), "{shown}");
    assert!(h.app.web_open.ask.is_none() && h.app.web_open.asking(), "the form stays for a correction");
    // Chosen again, the form starts empty.
    crate::toolbar::run_file_row(&mut h.app, "open_link");
    for i in 0..4 {
        frame(&mut h.app, &ctx, 0.7 + f64::from(i) * 0.1, Vec::new());
    }
    frame(&mut h.app, &ctx, 1.1, text("https://parts.example/bracket.sc"));
    frame(&mut h.app, &ctx, 1.2, vec![enter()]);
    frame(&mut h.app, &ctx, 1.3, Vec::new());
    assert_eq!(h.app.web_open.ask.as_ref().map(|a| a.design.address.site.as_str()), Some("parts.example"));
    assert!(asked.lock().unwrap().is_empty());
}
