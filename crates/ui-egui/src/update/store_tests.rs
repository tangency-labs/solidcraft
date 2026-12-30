//! The Mac App Store build (`mas`, issue #26091) leaves the updater out; every other build keeps it.

use super::*;

/// The `default = [...]` features line of a manifest in this workspace.
fn default_features(manifest: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(manifest);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    text.lines()
        .find(|l| l.trim_start().starts_with("default = ["))
        .unwrap_or_else(|| panic!("{} has no default features", path.display()))
        .to_string()
}

#[test]
fn the_store_build_is_never_a_default_feature() {
    // The DMG, the Linux and Windows packages and the browser build are built with the default
    // features: `mas` among them would take the updater out of all of them.
    for manifest in ["Cargo.toml", "../../apps/solidcraft/Cargo.toml"] {
        let line = default_features(manifest);
        assert!(!line.contains("\"mas\""), "{manifest}: {line}");
    }
}

#[cfg(feature = "mas")]
#[test]
fn the_store_build_never_checks_offers_or_installs() {
    assert!(!crate::help::listed("updates"));
    let mut h = crate::scenario::Harness::new();
    // Even with a feed, checks turned on and an organization asking for them.
    h.app.preferences.check_updates = true;
    h.app.updater.feed = Some(std::env::temp_dir().join("solidcraft-store-build-no-feed.json"));
    h.app.policy = crate::policy::Policy::from_json(r#"{"CheckForUpdates": 1}"#);
    assert!(!available(&mut h.app));
    assert!(!crate::help::available(&h.app, "updates"));
    h.frames(3);
    assert!(h.app.updater.rx.is_none() && h.app.updater.release.is_none());
    assert_eq!(h.app.updater.status, Status::Idle);
    let ctx = h.ctx.clone();
    check_now(&mut h.app, &ctx);
    h.frames(3);
    assert!(!h.app.updater.open, "no update window");
    assert!(h.app.updater.rx.is_none() && h.app.updater.release.is_none());
    assert!(install_method(&mut h.app).is_none());
}

/// #37497: another version put over the running store copy opens no Update window, on the way back
/// to the window or after a dialog that fails, which keeps its advice to quit and reopen.
#[cfg(feature = "mas")]
#[test]
fn the_store_build_offers_no_restart_when_its_app_is_replaced() {
    let mut h = crate::scenario::Harness::new();
    let bundle = h.dir.join("SolidCraft.app");
    std::fs::create_dir_all(bundle.join("Contents")).unwrap();
    let plist = "<plist><dict><key>CFBundleShortVersionString</key><string>999.1.0</string></dict></plist>";
    std::fs::write(bundle.join("Contents/Info.plist"), plist).unwrap();
    h.app.updater.kind = Some(InstallKind::MacApp(bundle));
    h.frame_with(vec![egui::Event::WindowFocused(true)]);
    h.frames(2);
    assert!(!h.app.updater.open, "no update window");
    h.app.services.pick_open = Some(Box::new(|_| panic!("unexpected NULL returned from +[NSOpenPanel openPanel]")));
    h.app.pick_open(|_, _| {});
    h.frames(2);
    let status = h.app.status.as_ref().map(|(text, _, _)| text.clone()).unwrap_or_default();
    assert!(status.contains("Quit and reopen SolidCraft") && !status.contains("is installed"), "{status}");
    assert!(!h.app.updater.open, "no update window after a failed dialog");
}
