//! iOS, Android, and the Mac App Store build (`mas`, issue #26091) leave the desktop updater out.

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

#[cfg(any(feature = "mas", target_os = "ios", target_os = "android"))]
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
