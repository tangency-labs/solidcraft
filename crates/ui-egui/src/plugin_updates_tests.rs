use super::*;
use serde_json::json;
use std::path::Path;
use std::sync::{Arc, Mutex};

#[cfg_attr(feature = "mas", allow(dead_code))] // only the GitHub tests use it, and the store build leaves them out
const API: &str = "https://api.github.com/repos/maker/gears/releases/latest";
const ASSET: &str = "https://github.com/maker/gears/releases/download/v1.1.0/gears.zip";

fn release(digest: Option<&str>) -> Vec<u8> {
    let mut asset = json!({"name":"gears.zip","browser_download_url":ASSET,"size":1});
    if let Some(digest) = digest {
        asset["digest"] = json!(std::format!("sha256:{digest}"));
    }
    serde_json::to_vec(&json!({"tag_name":"v1.1.0","draft":false,"prerelease":false,"assets":[asset]})).unwrap()
}

fn package(id: &str, version: &str) -> Vec<u8> {
    package_with_repository(id, version, Some("maker/gears"))
}

#[cfg_attr(feature = "mas", allow(dead_code))] // only the GitHub tests use it, and the store build leaves them out
fn package_without_repository(id: &str, version: &str) -> Vec<u8> {
    package_with_repository(id, version, None)
}

fn package_with_repository(id: &str, version: &str, repository: Option<&str>) -> Vec<u8> {
    let mut manifest = json!({"id":id,"name":"Gears","version":version,"description":"Spur gears","capabilities":["commands@0.1"],
        "runtime":{"module":"gears.wasm","entries":[{"name":"make"}],"commands":["solid.box"],
        "permissions":{"command_groups":["file"],"files":[{"name":"exports","write":true}]}}});
    if let Some(repository) = repository {
        manifest["updates"] = json!({"github":repository});
    }
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in
        [(std::format!("{id}/plugin.json"), serde_json::to_vec(&manifest).unwrap()), (std::format!("{id}/gears.wasm"), b"\0asm".to_vec())]
    {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        std::io::Write::write_all(&mut zip, &bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn sha256(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    sha2::Sha256::digest(bytes).iter().map(|b| std::format!("{b:02x}")).collect()
}

/// Gears 1.0.0 installed through the review, its folder given; the network answers with `answer`
/// and downloads `download`.
fn installed(answer: Result<Vec<u8>, FetchError>, download: Vec<u8>) -> (crate::scenario::Harness, Arc<Mutex<Vec<String>>>) {
    let mut h = crate::scenario::Harness::new();
    h.app.session.plugin_state.plugins_dir = Some(h.dir.join("plugins"));
    let zip = h.dir.join("gears-1.0.0.zip");
    std::fs::write(&zip, package("gears", "1.0.0")).unwrap();
    crate::plugin_install::review(&mut h.app, zip.to_string_lossy().into_owned());
    crate::plugins::tick(&mut h.app, &h.ctx, true);
    let mut ask = h.app.plugin_install.ask.take().expect("asks first");
    assert!(!ask.update);
    ask.grants.folders[0].folder = h.dir.clone();
    crate::plugin_install::install_now(&mut h.app, &ask);
    crate::plugins::tick(&mut h.app, &h.ctx, true);
    assert!(h.app.session.plugin_state.packages.contains_key("gears"));
    let calls = Arc::new(Mutex::new(Vec::new()));
    let seen = calls.clone();
    h.app.services.http_get = Some(Arc::new(move |url: &str| {
        seen.lock().unwrap().push(url.to_string());
        answer.clone()
    }));
    h.app.services.http_download = Some(Arc::new(move |url: &str, path: &Path, _: &dyn Fn(u64, Option<u64>) -> bool| {
        assert_eq!(url, ASSET);
        std::fs::write(path, &download).map_err(|e| FetchError::Failed(e.to_string()))
    }));
    (h, calls)
}

/// Frames until the background check and download are done.
fn settle(h: &mut crate::scenario::Harness) {
    for _ in 0..500 {
        tick(&mut h.app, &h.ctx);
        if h.app.plugin_updates.check.is_none() && h.app.plugin_updates.download.is_none() {
            crate::plugins::tick(&mut h.app, &h.ctx, true);
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the plugin update check never finished");
}

fn plugins_dir(h: &crate::scenario::Harness) -> PathBuf {
    h.dir.join("plugins")
}

fn page(h: &mut crate::scenario::Harness, size: egui::Vec2, evidence: Option<&str>) {
    let dir = plugins_dir(h);
    let ctx = crate::fonts::test_context();
    let mut textures = std::collections::HashMap::new();
    for frame in 0..6 {
        crate::scenario::clear_handles();
        let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        let mut output = ctx.run_ui(egui::RawInput { screen_rect: Some(bounds), time: Some(frame as f64 / 60.0), ..Default::default() }, |ui| {
            crate::ui_kit::scope(ui, |ui| crate::plugins::page_in_dir(&mut h.app, ui, Some(&dir)))
        });
        crate::ui_kit::test_textures_update(&mut textures, &output.textures_delta);
        output.textures_delta.clear();
        if frame == 5
            && let (Some(name), Ok(folder)) = (evidence, std::env::var("SOLIDCRAFT_PLUGINS_EVIDENCE"))
        {
            let image = crate::ui_kit::test_raster(&ctx, output.shapes, output.pixels_per_point, bounds, &textures);
            std::fs::create_dir_all(&folder).unwrap();
            image.save(Path::new(&folder).join(name)).unwrap();
        }
    }
}

#[cfg_attr(feature = "mas", allow(dead_code))] // only the GitHub tests use it, and the store build leaves them out
fn review_dialog(h: &mut crate::scenario::Harness, evidence: &str) -> String {
    let ctx = crate::fonts::test_context();
    let mut textures = std::collections::HashMap::new();
    let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 720.0));
    let mut text = String::new();
    for frame in 0..6 {
        let mut output = ctx.run_ui(egui::RawInput { screen_rect: Some(bounds), time: Some(frame as f64 / 60.0), ..Default::default() }, |ui| {
            crate::ui_kit::scope(ui, |ui| crate::plugin_install::show(&mut h.app, ui.ctx()));
        });
        crate::ui_kit::test_textures_update(&mut textures, &output.textures_delta);
        output.textures_delta.clear();
        if frame == 5 {
            text = crate::test_support::text_shapes(&output).map(|shape| shape.galley.text().to_owned()).collect::<Vec<_>>().join("\n");
            if let Ok(folder) = std::env::var("SOLIDCRAFT_PLUGINS_EVIDENCE") {
                let image = crate::ui_kit::test_raster(&ctx, output.shapes, output.pixels_per_point, bounds, &textures);
                std::fs::create_dir_all(&folder).unwrap();
                image.save(Path::new(&folder).join(evidence)).unwrap();
            }
        }
    }
    text
}

#[test]
fn a_release_is_offered_only_from_its_own_repository_as_a_stable_version() {
    let offer = parse_release(&release(Some(&"AB".repeat(32))), "maker/gears", "gears").unwrap();
    assert_eq!(offer, Offer { version: "1.1.0".into(), url: ASSET.into(), sha256: Some("ab".repeat(32)), repo: "maker/gears".into() });
    assert_eq!(parse_release(&release(Some(&"ab".repeat(32))), "Maker/Gears", "gears").unwrap().url, ASSET, "the owner's case may differ");
    let versioned = json!({"tag_name":"1.1.0","assets":[{"name":"gears-1.1.0.zip","digest":std::format!("sha256:{}", "cd".repeat(32)),
        "browser_download_url":"https://github.com/maker/gears/releases/download/1.1.0/gears-1.1.0.zip"}]});
    assert_eq!(parse_release(&serde_json::to_vec(&versioned).unwrap(), "maker/gears", "gears").unwrap().version, "1.1.0");
    for (field, value) in [
        ("prerelease", json!(true)),
        ("draft", json!(true)),
        ("tag_name", json!("v1.1.0-rc.1")),
        ("tag_name", json!("latest")),
        ("assets", json!([{"name":"gears.zip","browser_download_url":"https://github.com/maker/gears-evil/releases/download/v1.1.0/gears.zip"}])),
        ("assets", json!([{"name":"gears.zip","browser_download_url":"https://example.com/maker/gears/releases/download/v1.1.0/gears.zip"}])),
        ("assets", json!([{"name":"other.zip","browser_download_url":"https://github.com/maker/gears/releases/download/v1.1.0/other.zip"}])),
    ] {
        let mut answer: Value = serde_json::from_slice(&release(Some(&"ab".repeat(32)))).unwrap();
        answer[field] = value;
        assert!(parse_release(&serde_json::to_vec(&answer).unwrap(), "maker/gears", "gears").is_err(), "{field}");
    }
}

#[test]
fn a_rate_limit_ends_the_round_and_a_failure_skips_one_plugin() {
    let plugins = [("a".to_string(), "maker/a".to_string()), ("b".into(), "maker/b".into()), ("c".into(), "maker/c".into())];
    let asked = Mutex::new(Vec::new());
    let (offers, limited) = check_round(&plugins, &|url: &str| {
        asked.lock().unwrap().push(url.to_string());
        if url.contains("/a/") { Err(FetchError::Failed("offline".into())) } else { Err(FetchError::RateLimited { retry_after_s: 120 }) }
    });
    assert!(offers.is_empty());
    assert_eq!(limited, Some(120));
    assert_eq!(asked.lock().unwrap().len(), 2, "nothing more is asked after the rate limit");
}

// Checks and installs from GitHub: every build but the Mac App Store one (`mas`).
#[cfg(not(feature = "mas"))]
#[test]
fn a_url_package_uses_the_existing_review_before_installing_with_approved_folders() {
    crate::i18n::install();
    let mut h = crate::scenario::Harness::new();
    let root = plugins_dir(&h);
    h.app.session.plugin_state.plugins_dir = Some(root.clone());
    let package = package_without_repository("gears", "1.1.0");
    let answer = release(Some(&sha256(&package)));
    let responses = Arc::new(Mutex::new((answer, package, ASSET.to_string())));
    let calls = Arc::new(Mutex::new(Vec::new()));
    let seen = calls.clone();
    let metadata = responses.clone();
    h.app.services.http_get = Some(Arc::new(move |url: &str| {
        seen.lock().unwrap().push(url.to_string());
        assert_eq!(url, API);
        Ok(metadata.lock().unwrap().0.clone())
    }));
    let archive = responses.clone();
    h.app.services.http_download = Some(Arc::new(move |url: &str, path: &Path, _: &dyn Fn(u64, Option<u64>) -> bool| {
        let response = archive.lock().unwrap();
        assert_eq!(url, response.2);
        std::fs::write(path, &response.1).map_err(|e| FetchError::Failed(e.to_string()))
    }));
    let url = "https://github.com/maker/gears";
    crate::plugins::start_package(
        &mut h.app,
        "plugin.install",
        json!({"url":url,"dry_run":true}),
        crate::plugins::PackageAction::Describe { path: url.into() },
    )
    .unwrap();
    crate::plugins::tick(&mut h.app, &h.ctx, true);
    let ask = h.app.plugin_install.ask.as_ref().expect("the fetched package is reviewed");
    assert!(!ask.update);
    assert_eq!(ask.path, url);
    assert_eq!(ask.plugin["repository"], "maker/gears");
    assert!(ask.grants.command_groups.contains("file"));
    assert_eq!(ask.grants.folders.len(), 1);
    assert_eq!(ask.grants.folders[0].name, "exports");
    assert!(!ask.grants.folders[0].read && ask.grants.folders[0].write);
    assert!(h.app.session.plugin_state.packages.is_empty() && !root.join("gears").exists());
    assert!(h.app.preferences.plugin_grants.is_empty() && h.app.session.plugin_state.grants.is_empty());
    let text = review_dialog(&mut h, "plugin-url-review.png");
    assert!(text.contains("Install plugin") && text.contains("Gears 1.1.0") && text.contains("exports (write)"), "{text}");
    let mut ask = h.app.plugin_install.ask.take().unwrap();
    ask.grants.folders[0].folder = h.dir.clone();
    crate::plugin_install::install_now(&mut h.app, &ask);
    crate::plugins::tick(&mut h.app, &h.ctx, true);
    let manifest: Value = serde_json::from_slice(&std::fs::read(root.join("gears/plugin.json")).unwrap()).unwrap();
    assert_eq!(manifest["version"], "1.1.0");
    assert_eq!(manifest["updates"]["github"], "maker/gears");
    let grants = &h.app.preferences.plugin_grants["gears"];
    assert!(grants.command_groups.contains("file"));
    assert_eq!(grants.folders[0].folder, h.dir);
    assert!(!grants.folders[0].read && grants.folders[0].write);
    assert_eq!(*calls.lock().unwrap(), [API, API], "installation fetches the reviewed package again");
    let package = package_without_repository("gears", "1.2.0");
    let asset = "https://github.com/maker/gears/releases/download/v1.2.0/gears.zip";
    let mut answer: Value = serde_json::from_slice(&release(Some(&sha256(&package)))).unwrap();
    answer["tag_name"] = json!("v1.2.0");
    answer["assets"][0]["browser_download_url"] = json!(asset);
    *responses.lock().unwrap() = (serde_json::to_vec(&answer).unwrap(), package, asset.into());
    settle(&mut h);
    assert_eq!(h.app.plugin_updates.offers["gears"].version, "1.2.0");
    let plugin = crate::plugin_slots::preferences_inventory(&mut h.app, &root).into_iter().find(|p| p.id == "gears").unwrap();
    start(&mut h.app, &h.ctx, &plugin);
    settle(&mut h);
    let ask = h.app.plugin_install.ask.take().expect("the update without repository metadata is reviewed");
    assert!(ask.update);
    assert!(ask.plugin.get("repository").is_none(), "the downloaded update still installs from its local path");
    assert_eq!(repository(&h.app, &ask.path), Some("maker/gears"));
    assert_eq!(ask.grants.folders[0].folder, h.dir);
    let approval = ask.plugin["approval"].as_str().unwrap().to_string();
    crate::plugin_install::install_now(&mut h.app, &ask);
    crate::plugins::tick(&mut h.app, &h.ctx, true);
    tick(&mut h.app, &h.ctx);
    let manifest: Value = serde_json::from_slice(&std::fs::read(root.join("gears/plugin.json")).unwrap()).unwrap();
    assert_eq!(manifest["version"], "1.2.0");
    assert_eq!(manifest["updates"]["github"], "maker/gears");
    let published = solidcraft_engine::plugin::read_package(&root.join("gears").to_string_lossy()).unwrap();
    assert_eq!(published.approval, approval, "the reviewed approval covers the manifest published with its repository");
    assert_eq!(h.app.preferences.plugin_grants["gears"].package_hash.as_deref(), Some(approval.as_str()));
    assert_eq!(h.app.preferences.plugin_grants["gears"].folders[0].folder, h.dir);
    let inventory = crate::plugin_slots::preferences_inventory(&mut h.app, &root);
    assert_eq!(subscribed(&inventory), [("gears".into(), "maker/gears".into())], "later updates remain subscribed");
}

// Checks and installs from GitHub: every build but the Mac App Store one (`mas`).
#[cfg(not(feature = "mas"))]
#[test]
fn a_newer_release_puts_update_beside_the_toggle_and_updates_keeping_the_folders() {
    crate::i18n::install();
    let new = package("gears", "1.1.0");
    let (mut h, calls) = installed(Ok(release(Some(&sha256(&new)))), new);
    settle(&mut h);
    assert_eq!(*calls.lock().unwrap(), [API], "one request, to the plugin's own repository");
    assert_eq!(h.app.plugin_updates.offers["gears"].version, "1.1.0");
    // A turned-off plugin is offered its update too.
    h.app.preferences.disabled_plugins.insert("gears".into());
    page(&mut h, egui::vec2(1280.0, 720.0), Some("plugin-update-card-off.png"));
    assert!(crate::scenario::handle_at("prefs:plugin:gears:update").is_some());
    h.app.preferences.disabled_plugins.remove("gears");
    page(&mut h, egui::vec2(1280.0, 720.0), Some("plugin-update-card.png"));
    let update = crate::scenario::handle_at("prefs:plugin:gears:update").expect("Update shows");
    let toggle = crate::scenario::handle_at("prefs:plugin:gears").unwrap();
    assert!((update.y - toggle.y).abs() < 1.0 && update.x < toggle.x, "Update sits beside the toggle, before it: {update:?} {toggle:?}");
    // Update: download, check, then the same review as Install, keeping the folder at the same access.
    let dir = plugins_dir(&h);
    let plugin = crate::plugin_slots::preferences_inventory(&mut h.app, &dir).into_iter().find(|p| p.id == "gears").unwrap();
    start(&mut h.app, &h.ctx, &plugin);
    settle(&mut h);
    let ask = h.app.plugin_install.ask.as_ref().expect("the update is reviewed");
    assert!(ask.update);
    assert_eq!(ask.grants.folders[0].folder, h.dir, "the folder given to 1.0.0 stays");
    let text = review_dialog(&mut h, "plugin-update-review.png");
    assert!(text.contains("Update plugin") && text.contains("Gears 1.1.0") && text.contains("replaces the installed Gears 1.0.0"), "{text}");
    let ask = h.app.plugin_install.ask.take().unwrap();
    let cached = h.app.plugin_updates.pending.as_ref().unwrap().path.clone();
    assert!(cached.exists());
    crate::plugin_install::install_now(&mut h.app, &ask);
    crate::plugins::tick(&mut h.app, &h.ctx, true);
    tick(&mut h.app, &h.ctx);
    assert!(!cached.exists(), "the downloaded .zip is deleted after the install");
    let manifest: Value = serde_json::from_slice(&std::fs::read(plugins_dir(&h).join("gears/plugin.json")).unwrap()).unwrap();
    assert_eq!(manifest["version"], "1.1.0");
    assert_eq!(h.app.preferences.plugin_grants["gears"].folders[0].folder, h.dir);
    page(&mut h, egui::vec2(1280.0, 720.0), None);
    assert!(crate::scenario::handle_at("prefs:plugin:gears:update").is_none(), "1.1.0 is installed: no button");
    assert_eq!(calls.lock().unwrap().len(), 1, "no second check until tomorrow");
}

// Checks and installs from GitHub: every build but the Mac App Store one (`mas`).
#[cfg(not(feature = "mas"))]
#[test]
fn a_release_from_another_repository_is_not_offered() {
    crate::i18n::install();
    let (mut h, _) = installed(Err(FetchError::Failed("offline".into())), Vec::new());
    let dir = plugins_dir(&h);
    let mut plugin = crate::plugin_slots::preferences_inventory(&mut h.app, &dir).into_iter().find(|p| p.id == "gears").unwrap();
    let offer = Offer { version: "1.1.0".into(), url: ASSET.into(), sha256: Some("ab".repeat(32)), repo: "maker-a/gears".into() };
    h.app.plugin_updates.offers.insert("gears".into(), offer);
    plugin.updates = Some("maker-b/gears".into());
    assert!(offered(&h.app, &plugin).is_none(), "maker-a's release is not an update for maker-b's gears");
    plugin.updates = Some("Maker-A/Gears".into());
    assert!(offered(&h.app, &plugin).is_some(), "the owner's case may differ");
}

// Checks and installs from GitHub: every build but the Mac App Store one (`mas`).
#[cfg(not(feature = "mas"))]
#[test]
fn a_download_that_is_not_the_offered_package_is_refused() {
    crate::i18n::install();
    let new = package("gears", "1.1.0");
    // The checksum GitHub gives doesn't match: nothing is reviewed and nothing is left behind.
    let (mut h, _) = installed(Ok(release(Some(&"0".repeat(64)))), new.clone());
    settle(&mut h);
    let dir = plugins_dir(&h);
    let plugin = crate::plugin_slots::preferences_inventory(&mut h.app, &dir).into_iter().find(|p| p.id == "gears").unwrap();
    start(&mut h.app, &h.ctx, &plugin);
    settle(&mut h);
    assert!(h.app.plugin_install.ask.is_none());
    assert!(h.app.status.as_ref().unwrap().0.contains("checksum"), "{:?}", h.app.status);
    assert_eq!(std::fs::read_dir(plugins_dir(&h).join(".updates")).unwrap().count(), 0);
    // A release whose .zip holds another version is refused at the review.
    let wrong = package("gears", "1.2.0");
    let (mut h, _) = installed(Ok(release(Some(&sha256(&wrong)))), wrong);
    settle(&mut h);
    let dir = plugins_dir(&h);
    let plugin = crate::plugin_slots::preferences_inventory(&mut h.app, &dir).into_iter().find(|p| p.id == "gears").unwrap();
    start(&mut h.app, &h.ctx, &plugin);
    settle(&mut h);
    assert!(h.app.plugin_install.ask.is_none());
    assert!(h.app.status.as_ref().unwrap().0.contains("not gears 1.1.0"), "{:?}", h.app.status);
    tick(&mut h.app, &h.ctx);
    assert_eq!(std::fs::read_dir(plugins_dir(&h).join(".updates")).unwrap().count(), 0);
    let manifest: Value = serde_json::from_slice(&std::fs::read(plugins_dir(&h).join("gears/plugin.json")).unwrap()).unwrap();
    assert_eq!(manifest["version"], "1.0.0");
}

// Checks and installs from GitHub: every build but the Mac App Store one (`mas`).
#[cfg(not(feature = "mas"))]
#[test]
fn an_update_cannot_change_the_recorded_repository() {
    crate::i18n::install();
    let new = package_with_repository("gears", "1.1.0", Some("other/gears"));
    let (mut h, _) = installed(Ok(release(Some(&sha256(&new)))), new);
    settle(&mut h);
    let root = plugins_dir(&h);
    let plugin = crate::plugin_slots::preferences_inventory(&mut h.app, &root).into_iter().find(|p| p.id == "gears").unwrap();
    let grants = h.app.preferences.plugin_grants.clone();
    start(&mut h.app, &h.ctx, &plugin);
    settle(&mut h);
    assert!(h.app.plugin_install.ask.is_none());
    assert!(h.app.status.as_ref().unwrap().0.contains("different GitHub repository"), "{:?}", h.app.status);
    let manifest: Value = serde_json::from_slice(&std::fs::read(root.join("gears/plugin.json")).unwrap()).unwrap();
    assert_eq!(manifest["version"], "1.0.0");
    assert_eq!(manifest["updates"]["github"], "maker/gears");
    assert_eq!(h.app.preferences.plugin_grants, grants);
}

// Checks and installs from GitHub: every build but the Mac App Store one (`mas`).
#[cfg(not(feature = "mas"))]
#[test]
fn offline_or_with_automatic_checks_off_nothing_shows() {
    crate::i18n::install();
    let (mut h, calls) = installed(Err(FetchError::Failed("offline".into())), Vec::new());
    let status = h.app.status.clone();
    settle(&mut h);
    assert_eq!(calls.lock().unwrap().len(), 1);
    assert!(h.app.plugin_updates.offers.is_empty());
    assert_eq!(h.app.status, status, "a failed check says nothing");
    let (mut h, calls) = installed(Ok(release(Some(&"ab".repeat(32)))), Vec::new());
    h.app.preferences.check_updates = false;
    settle(&mut h);
    assert!(calls.lock().unwrap().is_empty(), "no request at all");
    page(&mut h, egui::vec2(1280.0, 720.0), None);
    assert!(crate::scenario::handle_at("prefs:plugin:gears:update").is_none());
}

#[test]
fn a_release_without_a_digest_is_not_offered() {
    let error = parse_release(&release(None), "maker/gears", "gears").unwrap_err();
    assert_eq!(error, FetchError::Failed("the latest release lists no sha256 digest for gears.zip".into()));
    for bad in ["md5:00".to_string(), std::format!("sha256:{}", "z".repeat(64)), std::format!("sha256:{}", "a".repeat(63))] {
        let mut answer: Value = serde_json::from_slice(&release(None)).unwrap();
        answer["assets"][0]["digest"] = json!(bad);
        assert!(parse_release(&serde_json::to_vec(&answer).unwrap(), "maker/gears", "gears").is_err(), "{bad}");
    }
}

// Checks and installs from GitHub: every build but the Mac App Store one (`mas`).
#[cfg(not(feature = "mas"))]
#[test]
fn a_rate_limit_holds_the_app_check_too() {
    crate::i18n::install();
    let (mut h, _) = installed(Err(FetchError::RateLimited { retry_after_s: 600 }), Vec::new());
    settle(&mut h);
    let until = h.app.preferences.update.rate_limited_until;
    assert!(until > unix_now() + 500.0 && until <= unix_now() + 600.0, "{until}");
}

/// The Mac App Store build (`mas`, issue #26091) installs plugins from a file only: it never asks
/// GitHub about a plugin's updates, offers one or downloads one, even for a plugin that names its
/// repository and has a newer release that every other build would offer.
#[cfg(feature = "mas")]
#[test]
fn the_store_build_never_checks_offers_or_downloads_plugin_updates() {
    crate::i18n::install();
    let new = package("gears", "1.1.0");
    let (mut h, calls) = installed(Ok(release(Some(&sha256(&new)))), new);
    settle(&mut h);
    assert!(calls.lock().unwrap().is_empty(), "no request at all");
    assert!(h.app.plugin_updates.offers.is_empty());
    // An offer that got there anyway shows no Update button and downloads nothing.
    let offer = parse_release(&release(Some(&"ab".repeat(32))), "maker/gears", "gears").unwrap();
    h.app.plugin_updates.offers.insert("gears".into(), offer);
    page(&mut h, egui::vec2(1280.0, 720.0), None);
    assert!(crate::scenario::handle_at("prefs:plugin:gears").is_some(), "the card shows");
    assert!(crate::scenario::handle_at("prefs:plugin:gears:update").is_none());
    let dir = plugins_dir(&h);
    let plugin = crate::plugin_slots::preferences_inventory(&mut h.app, &dir).into_iter().find(|p| p.id == "gears").unwrap();
    start(&mut h.app, &h.ctx, &plugin);
    assert!(h.app.plugin_updates.download.is_none() && h.app.plugin_updates.pending.is_none());
    assert!(h.app.plugin_install.ask.is_none());
}

// Managed document regression tests: injected fetches never use the network.
fn managed_entry(bytes: &[u8], version: &str) -> Value {
    use crate::policy::document::*;
    json!([{ID:"gears", VERSION:version, URL:"https://example.org/gears.zip", SHA256:sha256(bytes)}])
}

#[test]
fn managed_plugins_lifecycle() {
    let mut h = crate::scenario::Harness::new();
    let dir = h.dir.join("plugins");
    h.app.session.plugin_state.plugins_dir = Some(dir.clone());
    let first = package("gears", "1.0.0");
    crate::managed_plugins::reconcile(&mut h.app.session, &managed_entry(&first, "1.0.0"), &|_, _, _| Ok(first.clone())).unwrap();
    let installed = solidcraft_engine::plugin::read_package(&dir.join("gears").to_string_lossy()).unwrap();
    assert!(crate::managed_plugins::owned(&dir.join("gears"), &installed.approval));
    assert!(h.app.session.execute("plugin.remove", &json!({"id":"gears"})).is_err());
    assert!(h.app.session.plugin_state.grants["gears"].folders.is_empty(), "document grants no folders");
    let next = package("gears", "2.0.0");
    crate::managed_plugins::reconcile(&mut h.app.session, &managed_entry(&next, "2.0.0"), &|_, _, _| Ok(next.clone())).unwrap();
    assert_eq!(solidcraft_engine::plugin::read_package(&dir.join("gears").to_string_lossy()).unwrap().manifest.version, "2.0.0");
    let user = solidcraft_engine::plugin::install::unpack(&package("personal", "1.0.0")).unwrap();
    solidcraft_engine::plugin::install::install(&user, &dir, false).unwrap();
    crate::managed_plugins::reconcile(&mut h.app.session, &json!([]), &|_, _, _| Err("must not fetch".into())).unwrap();
    assert!(!dir.join("gears").exists());
    assert!(dir.join("personal").exists());
    let user = solidcraft_engine::plugin::install::unpack(&first).unwrap();
    solidcraft_engine::plugin::install::install(&user, &dir, false).unwrap();
    crate::managed_plugins::reconcile(&mut h.app.session, &managed_entry(&next, "2.0.0"), &|_, _, _| Err("must not fetch user plugin".into()))
        .unwrap();
    assert_eq!(solidcraft_engine::plugin::read_package(&dir.join("gears").to_string_lossy()).unwrap().manifest.version, "1.0.0");
    crate::managed_plugins::reconcile(&mut h.app.session, &json!([]), &|_, _, _| Err("must not fetch".into())).unwrap();
    assert!(dir.join("gears").exists());
}

#[test]
fn managed_plugins_failures_keep_current() {
    let mut h = crate::scenario::Harness::new();
    let dir = h.dir.join("plugins");
    h.app.session.plugin_state.plugins_dir = Some(dir.clone());
    let first = package("gears", "1.0.0");
    crate::managed_plugins::reconcile(&mut h.app.session, &managed_entry(&first, "1.0.0"), &|_, _, _| Ok(first.clone())).unwrap();
    let next = package("gears", "2.0.0");
    let section = managed_entry(&next, "2.0.0");
    assert!(crate::managed_plugins::reconcile(&mut h.app.session, &section, &|_, _, _| Err("unreachable".into())).is_err());
    assert!(crate::managed_plugins::reconcile(&mut h.app.session, &section, &|_, _, _| Ok(first.clone())).is_err(), "bad hash");
    assert!(crate::managed_fetch::verify(b"oversized", &sha256(b"oversized"), 2).is_err());
    assert!(
        crate::managed_plugins::reconcile(&mut h.app.session, &section, &|_, _, max| Ok(vec![0; max + 1])).is_err(),
        "oversized fetch is refused before unpacking"
    );
    let mut hostile = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    hostile.start_file("../escape", zip::write::SimpleFileOptions::default()).unwrap();
    std::io::Write::write_all(&mut hostile, b"hostile").unwrap();
    let hostile = hostile.finish().unwrap().into_inner();
    assert!(crate::managed_plugins::reconcile(&mut h.app.session, &managed_entry(&hostile, "2.0.0"), &|_, _, _| Ok(hostile.clone())).is_err());

    for bytes in [b"hostile zip".to_vec(), vec![], b"PK\x03\x04".to_vec()] {
        assert!(crate::managed_plugins::reconcile(&mut h.app.session, &managed_entry(&bytes, "2.0.0"), &|_, _, _| Ok(bytes.clone())).is_err());
    }
    for section in [json!(null), json!({}), json!([null]), json!([{ "Id":"../escape" }])] {
        assert!(crate::managed_plugins::reconcile(&mut h.app.session, &section, &|_, _, _| Err("must not fetch".into())).is_err());
    }
    assert_eq!(solidcraft_engine::plugin::read_package(&dir.join("gears").to_string_lossy()).unwrap().manifest.version, "1.0.0");
}

#[test]
fn managed_completion_keeps_new_hash_and_concurrent_consent() {
    for edit in ["none", "revoke", "edit"] {
        let mut h = crate::scenario::Harness::new();
        h.app.session.plugin_state.plugins_dir = Some(h.dir.join("plugins"));
        let first = package("gears", "1.0.0");
        crate::managed_plugins::reconcile(&mut h.app.session, &managed_entry(&first, "1.0.0"), &|_, _, _| Ok(first.clone())).unwrap();
        crate::plugins::persist_grants(&mut h.app).unwrap();
        let baseline = h.app.session.plugin_state.grants.clone();
        let mut worker = h.app.session.scratch();
        let next = package("gears", "2.0.0");
        let mut changed = std::collections::BTreeSet::new();
        crate::managed_plugins::reconcile_changes(&mut worker, &managed_entry(&next, "2.0.0"), &|_, _, _| Ok(next.clone()), &mut changed).unwrap();
        let new_hash = worker.plugin_state.grants["gears"].package_hash.clone();
        assert_ne!(new_hash, baseline["gears"].package_hash);
        match edit {
            "revoke" => {
                h.app.preferences.plugin_grants.remove("gears");
            }
            "edit" => {
                h.app.preferences.plugin_grants.get_mut("gears").unwrap().command_groups.insert("file".into());
            }
            _ => {}
        }
        let live = h.app.preferences.plugin_grants.clone();
        h.app.plugin_menu.loaded = true;
        crate::managed_plugins::adopt(&mut h.app, worker.plugin_state, &baseline, &changed, Ok(()));
        assert!(!h.app.plugin_menu.loaded, "ribbon discovery must refresh without opening the menu");
        if edit == "none" {
            assert_eq!(h.app.session.plugin_state.grants["gears"].package_hash, new_hash);
            assert_eq!(h.app.preferences.plugin_grants, h.app.session.plugin_state.grants);
        } else {
            assert_eq!(h.app.session.plugin_state.grants, live);
            assert_eq!(h.app.preferences.plugin_grants, live);
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn managed_budgets_do_not_depend_on_package_order() {
    let mib = 1024 * 1024;
    for sizes in [[(10, 70), (2, 3)], [(2, 3), (10, 70)]] {
        let mut budget = crate::managed_plugins::Budget::default();
        for (compressed, unpacked) in sizes {
            budget.add(compressed * mib, 0).unwrap();
            budget.add(0, unpacked * mib).unwrap();
        }
    }
    let mut budget = crate::managed_plugins::Budget::default();
    budget.add(80 * mib, 256 * mib).unwrap();
    assert!(budget.add(1, 0).unwrap_err().contains("download"));
    let mut budget = crate::managed_plugins::Budget::default();
    assert!(budget.add(0, 256 * mib + 1).unwrap_err().contains("unpacked"));
}

#[test]
fn managed_removal_scans_past_leftover_directories() {
    let mut h = crate::scenario::Harness::new();
    let dir = h.dir.join("plugins");
    std::fs::create_dir_all(&dir).unwrap();
    for i in 0..1100 {
        std::fs::create_dir(dir.join(std::format!(".replaced-{i}"))).unwrap();
    }
    h.app.session.plugin_state.plugins_dir = Some(dir.clone());
    let bytes = package("gears", "1.0.0");
    crate::managed_plugins::reconcile(&mut h.app.session, &managed_entry(&bytes, "1.0.0"), &|_, _, _| Ok(bytes.clone())).unwrap();
    crate::managed_plugins::reconcile(&mut h.app.session, &json!([]), &|_, _, _| Err("no fetch".into())).unwrap();
    assert!(!dir.join("gears").exists());
    assert!(dir.join(".replaced-0").exists());
}

#[test]
fn managed_failure_text_allows_partial_changes_in_every_locale() {
    let texts: Value = serde_json::from_str(include_str!("../../../assets/locales/pending/managed-plugins.json")).unwrap();
    assert_eq!(texts.as_object().unwrap().len(), 8);
    for messages in texts.as_object().unwrap().values() {
        let text = messages["managed.failed"].as_str().unwrap();
        assert!(text.contains("{reason}"));
    }
    assert!(texts["en"]["managed.failed"].as_str().unwrap().contains("some changes may already have been applied"));
}

#[test]
fn managed_failure_after_install_keeps_completed_change() {
    use crate::policy::document::*;
    let mut h = crate::scenario::Harness::new();
    let dir = h.dir.join("plugins");
    h.app.session.plugin_state.plugins_dir = Some(dir.clone());
    let baseline = h.app.session.plugin_state.grants.clone();
    let first = package("gears", "1.0.0");
    let second = package("wheels", "1.0.0");
    let section = json!([
        {ID:"gears", VERSION:"1.0.0", URL:"https://example.org/first.zip", SHA256:sha256(&first)},
        {ID:"wheels", VERSION:"1.0.0", URL:"https://example.org/second.zip", SHA256:sha256(&second)}
    ]);
    let mut worker = h.app.session.scratch();
    let mut changed = std::collections::BTreeSet::new();
    let result = crate::managed_plugins::reconcile_changes(
        &mut worker,
        &section,
        &|url, _, _| {
            if url.ends_with("first.zip") {
                Ok(first.clone())
            } else {
                // The second target appears after preflight but cannot be read as a package.
                std::fs::create_dir_all(dir.join("wheels")).unwrap();
                std::fs::write(dir.join("wheels").join(crate::managed_plugins::ORIGIN), b"invalid").unwrap();
                Ok(second.clone())
            }
        },
        &mut changed,
    );
    assert!(result.is_err());
    assert_eq!(changed, ["gears".to_owned()].into_iter().collect());
    h.app.plugin_menu.loaded = true;
    crate::managed_plugins::adopt(&mut h.app, worker.plugin_state, &baseline, &changed, result);
    assert!(dir.join("gears").exists());
    assert!(!h.app.plugin_menu.loaded);
    let installed = solidcraft_engine::plugin::read_package(&dir.join("gears").to_string_lossy()).unwrap();
    assert_eq!(h.app.preferences.plugin_grants["gears"].package_hash.as_deref(), Some(installed.approval.as_str()));
}
