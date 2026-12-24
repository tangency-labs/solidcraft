use super::*;
use serde_json::json;
use std::collections::BTreeMap;

#[test]
fn versions_compare_as_semver() {
    assert!(is_newer("v0.10.0", "0.9.0"));
    assert!(is_newer("v0.10.0", "0.9.12"), "0.10 is after 0.9.12, not before it as text would sort");
    assert!(is_newer("v1.0.0", "0.10.0"));
    assert!(!is_newer("v0.10.0", "0.10.0"));
    assert!(!is_newer("v0.9.0", "0.10.0"));
    // A release candidate is older than its release; the release is offered to it.
    assert!(is_newer("v0.11.0", "0.11.0-rc.2"));
    // A prerelease is never offered (releases/latest never returns one anyway).
    assert!(!is_newer("v0.12.0-rc.1", "0.11.0"));
    assert!(!is_newer("garbage", "0.9.0"));
    assert!(!is_newer("v0.10.0", "not a version"));
}

#[test]
fn nightlies_count_as_the_release_they_follow() {
    // Built from main after 0.10.0: not nagged about 0.10.0 itself.
    assert!(!is_newer("v0.10.0", "0.10.0-nightly.20261015.37.1"));
    assert!(!is_newer("v0.9.0", "0.10.0-nightly.20261015.37.1"));
    // A newer stable release is offered.
    assert!(is_newer("v0.11.0", "0.10.0-nightly.20261015.37.1"));
    assert!(is_newer("v0.10.0", "0.9.0-nightly.20261014.36.1"));
}

#[test]
fn test_builds_are_recognised() {
    assert!(is_test_version("0.43.0-test+abc1234"));
    assert!(is_test_version("0.43.0-test"));
    assert!(!is_test_version("0.43.0"));
    assert!(!is_test_version("0.43.0-rc.1"));
    assert!(!is_test_version("0.43.0-nightly.20261115.7.1"));
    assert!(!is_test_version("not a version"));
}

fn probe(os: &str, release: bool, env: &[(&str, &str)], exe: &str, files: &[&str]) -> InstallKind {
    let env: BTreeMap<String, String> = env.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    let files: Vec<PathBuf> = files.iter().map(PathBuf::from).collect();
    let get = |k: &str| env.get(k).cloned();
    let exists = |p: &Path| files.iter().any(|f| f == p);
    detect(&Probe { os, release_build: release, env: &get, exe: Some(PathBuf::from(exe)), exists: &exists, msi_dir: None, msi_user_dir: None })
}

#[test]
fn install_kinds_are_told_apart() {
    let home = "/home/me/Apps/solidcraft";
    assert_eq!(probe("linux", false, &[("APPIMAGE", "/x.AppImage")], home, &[]), InstallKind::Dev, "dev builds never check");
    assert_eq!(probe("linux", true, &[("FLATPAK_ID", APP_ID)], "/app/bin/solidcraft", &[]), InstallKind::Flatpak(APP_ID.into()));
    let snap = |rev: &str| {
        probe(
            "linux",
            true,
            &[("SNAP", "/snap/solidcraft/12"), ("SNAP_NAME", "solidcraft"), ("SNAP_REVISION", rev)],
            "/snap/solidcraft/12/usr/bin/solidcraft",
            &[],
        )
    };
    assert_eq!(snap("12"), InstallKind::Snap { store: true });
    assert_eq!(snap("x3"), InstallKind::Snap { store: false }, "installed from a file with --dangerous");
    assert_eq!(
        probe("linux", true, &[("APPIMAGE", "/home/me/SolidCraft.AppImage")], "/tmp/.mount_SolidXYZ/usr/bin/solidcraft", &[]),
        InstallKind::AppImage("/home/me/SolidCraft.AppImage".into())
    );
    // An empty variable doesn't count.
    assert_eq!(probe("linux", true, &[("APPIMAGE", "")], "/opt/sc/bin/solidcraft", &[]), InstallKind::LinuxTarball);
    assert_eq!(
        probe("linux", true, &[], "/usr/bin/solidcraft", &["/var/lib/dpkg/info/solidcraft.list", "/var/lib/rpm"]),
        InstallKind::Deb { repo: false }
    );
    // The apt repository's source, in either format: apt updates it.
    for source in ["/etc/apt/sources.list.d/solidcraft.list", "/etc/apt/sources.list.d/solidcraft.sources"] {
        assert_eq!(
            probe("linux", true, &[], "/usr/bin/solidcraft", &["/var/lib/dpkg/info/solidcraft.list", source]),
            InstallKind::Deb { repo: true }
        );
    }
    assert_eq!(probe("linux", true, &[], "/usr/bin/solidcraft", &["/var/lib/rpm"]), InstallKind::Rpm);
    assert_eq!(probe("linux", true, &[], "/usr/bin/solidcraft", &["/usr/lib/sysimage/rpm"]), InstallKind::Rpm);
    assert_eq!(probe("linux", true, &[], "/usr/bin/solidcraft", &[]), InstallKind::Other);
    assert_eq!(probe("linux", true, &[], home, &[]), InstallKind::LinuxTarball);

    let pf = [("ProgramFiles", "C:\\Program Files"), ("ProgramFiles(x86)", "C:\\Program Files (x86)")];
    assert_eq!(probe("windows", true, &pf, "C:\\Program Files\\SolidCraft\\solidcraft.exe", &[]), InstallKind::WindowsMsi);
    assert_eq!(probe("windows", true, &pf, "c:\\program files\\SolidCraft\\solidcraft.exe", &[]), InstallKind::WindowsMsi, "case-insensitive");
    // "C:\Program Files Extra" is not under "C:\Program Files".
    assert_eq!(probe("windows", true, &pf, "C:\\Program Files Extra\\solidcraft.exe", &[]), InstallKind::WindowsExe);
    let portable = "C:\\Users\\me\\solidcraft-0.10.0-windows-x64-portable\\solidcraft.exe";
    let cli = "C:\\Users\\me\\solidcraft-0.10.0-windows-x64-portable\\solidcraft-cli.exe";
    // Path::parent splits on `\` only on Windows; this test describes the layout either way.
    if cfg!(windows) {
        assert_eq!(probe("windows", true, &pf, portable, &[cli]), InstallKind::WindowsPortable);
    }
    assert_eq!(probe("windows", true, &pf, "C:\\Users\\me\\Downloads\\SolidCraft-0.10.0-windows-x64.exe", &[]), InstallKind::WindowsExe);

    assert_eq!(
        probe("macos", true, &[], "/Applications/SolidCraft.app/Contents/MacOS/solidcraft", &[]),
        InstallKind::MacApp("/Applications/SolidCraft.app".into())
    );
    assert_eq!(probe("macos", true, &[], "/usr/local/bin/solidcraft", &[]), InstallKind::Other);
    assert_eq!(probe("macos", false, &[], "/Applications/SolidCraft.app/Contents/MacOS/solidcraft", &[]), InstallKind::Dev);
    assert_eq!(probe("freebsd", true, &[], "/usr/local/bin/solidcraft", &[]), InstallKind::Other);
    assert!(!InstallKind::Dev.checks() && !InstallKind::Web.checks() && InstallKind::Snap { store: true }.checks());
    assert!(!InstallKind::Flatpak(APP_ID.into()).checks(), "the Flatpak has no network permission; Flatpak updates it");
}

#[test]
fn portable_windows_layout_is_recognised() {
    let exe = PathBuf::from("/portable/solidcraft.exe");
    let get = |k: &str| (k == "ProgramFiles").then(|| "C:\\Program Files".to_string());
    let exists = |p: &Path| p == Path::new("/portable/solidcraft-cli.exe");
    assert_eq!(
        detect(&Probe { os: "windows", release_build: true, env: &get, exe: Some(exe), exists: &exists, msi_dir: None, msi_user_dir: None }),
        InstallKind::WindowsPortable
    );
}

/// #1870: the installer's wizard can put SolidCraft anywhere, and it puts solidcraft-cli.exe
/// beside it as the portable zip does. The folder it recorded is what tells its copy apart.
#[test]
fn an_msi_install_outside_program_files_is_recognised() {
    let exe = PathBuf::from(r"D:\Program Files\SolidCraft\solidcraft.exe");
    let get = |k: &str| match k {
        "ProgramFiles" | "ProgramW6432" => Some(r"C:\Program Files".to_string()),
        "ProgramFiles(x86)" => Some(r"C:\Program Files (x86)".to_string()),
        _ => None,
    };
    // solidcraft-cli.exe is beside it.
    let exists = |_: &Path| true;
    let kind = |msi_dir: Option<&str>| {
        detect(&Probe {
            os: "windows",
            release_build: true,
            env: &get,
            exe: Some(exe.clone()),
            exists: &exists,
            msi_dir: msi_dir.map(PathBuf::from),
            msi_user_dir: None,
        })
    };
    // The installer records [INSTALLFOLDER], which ends in a backslash; Windows paths ignore case.
    assert_eq!(kind(Some(r"D:\Program Files\SolidCraft\")), InstallKind::WindowsMsi);
    assert_eq!(kind(Some(r"d:\program files\solidcraft")), InstallKind::WindowsMsi);
    // No installer copy here: the portable zip, as before.
    assert_eq!(kind(None), InstallKind::WindowsPortable);
    assert_eq!(kind(Some("")), InstallKind::WindowsPortable);
    assert_eq!(kind(Some(r"D:\Program Files\SolidCraft2\")), InstallKind::WindowsPortable, "a folder whose name only starts the same");
}

/// A "just for me" MSI install (`%LocalAppData%\Programs\SolidCraft`, recorded under HKCU) is
/// updated by the MSI in the per-user context, not swapped like the portable zip beside which it
/// looks the same; an all-users record of the same folder wins.
#[test]
fn per_user_msi_install_is_told_apart() {
    let exe = PathBuf::from(r"C:\Users\a b\AppData\Local\Programs\SolidCraft\solidcraft.exe");
    let get = |k: &str| match k {
        "ProgramFiles" | "ProgramW6432" => Some(r"C:\Program Files".to_string()),
        "LOCALAPPDATA" => Some(r"C:\Users\a b\AppData\Local".to_string()),
        _ => None,
    };
    let exists = |_: &Path| true;
    let kind = |machine: Option<&str>, user: Option<&str>| {
        detect(&Probe {
            os: "windows",
            release_build: true,
            env: &get,
            exe: Some(exe.clone()),
            exists: &exists,
            msi_dir: machine.map(PathBuf::from),
            msi_user_dir: user.map(PathBuf::from),
        })
    };
    let here = r"c:\users\a b\appdata\local\programs\solidcraft\";
    assert_eq!(kind(None, Some(here)), InstallKind::WindowsMsiPerUser);
    assert_eq!(kind(Some(r"C:\Program Files\SolidCraft\"), Some(here)), InstallKind::WindowsMsiPerUser, "an all-users install elsewhere");
    assert_eq!(kind(Some(here), Some(here)), InstallKind::WindowsMsi);
    // One recorded folder inside the other: the deeper one is the install.
    assert_eq!(kind(Some(r"C:\Users\a b\AppData\Local\Programs\"), Some(here)), InstallKind::WindowsMsiPerUser);
    assert_eq!(kind(Some(here), Some(r"C:\Users\a b\AppData\Local\Programs")), InstallKind::WindowsMsi);
    assert_eq!(kind(None, None), InstallKind::WindowsPortable);
    assert_eq!(asset_name(&InstallKind::WindowsMsiPerUser, "x86_64", "0.51.0").as_deref(), Some("solidcraft-windows-x64.msi"));
}

/// The assets of v0.10.0, as published.
fn release() -> Release {
    let names = [
        "SHA256SUMS.txt",
        "solidcraft-0.10.0-linux-x86_64.AppImage",
        "solidcraft-0.10.0-linux-x86_64.AppImage.zsync",
        "solidcraft-0.10.0-linux-x86_64.tar.gz",
        "solidcraft-0.10.0-linux-aarch64.tar.gz",
        "SolidCraft-0.10.0-windows-x64.exe",
        "solidcraft-linux-aarch64.AppImage",
        "solidcraft-linux-aarch64.deb",
        "solidcraft-linux-x86_64.AppImage",
        "solidcraft-linux-x86_64.deb",
        "solidcraft-linux-x86_64.flatpak",
        "solidcraft-linux-x86_64.rpm",
        "solidcraft-linux-x86_64.snap",
        "solidcraft-macos-aarch64.dmg",
        "solidcraft-macos-universal.dmg",
        "solidcraft-macos-x86_64.dmg",
        "solidcraft-windows-arm64-portable.zip",
        "solidcraft-windows-arm64.msi",
        "solidcraft-windows-x64-portable.zip",
        "solidcraft-windows-x64.msi",
        "solidcraft-windows-x86-portable.zip",
        "solidcraft-windows-x86.msi",
    ];
    let assets: Vec<Value> = names
        .iter()
        .map(|n| json!({"name": n, "size": 10, "browser_download_url": format!("https://github.com/bherbruck/solidcraft/releases/download/v0.10.0/{n}")}))
        .collect();
    let body = json!({
        "tag_name": "v0.10.0", "name": "SolidCraft v0.10.0", "body": "**What's new**\n\n- Surface tools.",
        "html_url": "https://github.com/bherbruck/solidcraft/releases/tag/v0.10.0", "draft": false, "prerelease": false, "assets": assets,
    });
    Release::parse(body.to_string().as_bytes()).unwrap()
}

#[test]
fn a_lone_exe_falls_back_to_the_raw_exe_when_a_release_has_no_portable_zip() {
    let mut r = release();
    r.assets.retain(|a| !a.name.ends_with("-portable.zip"));
    let name = |arch: &str| r.asset_for(&InstallKind::WindowsExe, arch).map(|a| a.name.clone());
    assert_eq!(name("x86_64").as_deref(), Some("SolidCraft-0.10.0-windows-x64.exe"));
    // Only x64 ever had the raw .exe.
    assert_eq!(name("aarch64"), None);
}

#[test]
fn each_installation_gets_its_own_file() {
    let r = release();
    let name = |k: InstallKind, arch: &str| r.asset_for(&k, arch).map(|a| a.name.clone());
    assert_eq!(name(InstallKind::AppImage("/a".into()), "x86_64").as_deref(), Some("solidcraft-linux-x86_64.AppImage"));
    assert_eq!(name(InstallKind::AppImage("/a".into()), "aarch64").as_deref(), Some("solidcraft-linux-aarch64.AppImage"));
    assert_eq!(name(InstallKind::Deb { repo: false }, "x86_64").as_deref(), Some("solidcraft-linux-x86_64.deb"));
    assert_eq!(name(InstallKind::Rpm, "x86_64").as_deref(), Some("solidcraft-linux-x86_64.rpm"));
    assert_eq!(name(InstallKind::LinuxTarball, "aarch64").as_deref(), Some("solidcraft-0.10.0-linux-aarch64.tar.gz"));
    assert_eq!(name(InstallKind::WindowsMsi, "x86_64").as_deref(), Some("solidcraft-windows-x64.msi"));
    assert_eq!(name(InstallKind::WindowsMsi, "aarch64").as_deref(), Some("solidcraft-windows-arm64.msi"));
    assert_eq!(name(InstallKind::WindowsMsi, "x86").as_deref(), Some("solidcraft-windows-x86.msi"));
    assert_eq!(name(InstallKind::WindowsPortable, "x86_64").as_deref(), Some("solidcraft-windows-x64-portable.zip"));
    // The lone .exe updates from the portable zip (the same app, compressed).
    assert_eq!(name(InstallKind::WindowsExe, "x86_64").as_deref(), Some("solidcraft-windows-x64-portable.zip"));
    assert_eq!(name(InstallKind::WindowsExe, "aarch64").as_deref(), Some("solidcraft-windows-arm64-portable.zip"));
    assert_eq!(name(InstallKind::MacApp("/A.app".into()), "aarch64").as_deref(), Some("solidcraft-macos-aarch64.dmg"));
    assert_eq!(name(InstallKind::MacApp("/A.app".into()), "x86_64").as_deref(), Some("solidcraft-macos-x86_64.dmg"));
    assert_eq!(name(InstallKind::Other, "x86_64"), None);
    assert_eq!(name(InstallKind::Deb { repo: false }, "riscv64"), None);
    // Download: the file, or the page when there is none or a package manager updates it.
    assert_eq!(
        r.download_url(&InstallKind::WindowsMsi, "x86_64"),
        "https://github.com/bherbruck/solidcraft/releases/download/v0.10.0/solidcraft-windows-x64.msi"
    );
    assert_eq!(r.download_url(&InstallKind::Other, "x86_64"), "https://github.com/bherbruck/solidcraft/releases/tag/v0.10.0");
    assert_eq!(r.download_url(&InstallKind::Flatpak(APP_ID.into()), "x86_64"), r.page);
    assert_eq!(r.download_url(&InstallKind::Snap { store: true }, "x86_64"), r.page);
    assert_eq!(
        r.download_url(&InstallKind::Snap { store: false }, "x86_64"),
        "https://github.com/bherbruck/solidcraft/releases/download/v0.10.0/solidcraft-linux-x86_64.snap"
    );
    assert_eq!(
        InstallKind::Snap { store: false }.update_command(Some("solidcraft-linux-x86_64.snap")).as_deref(),
        Some("sudo snap install --dangerous ./solidcraft-linux-x86_64.snap")
    );
    assert_eq!(InstallKind::Flatpak(APP_ID.into()).update_command(None).as_deref(), Some("flatpak update io.tangencylabs.solidcraft"));
    assert_eq!(
        InstallKind::Deb { repo: false }.update_command(Some("solidcraft-linux-x86_64.deb")).as_deref(),
        Some("sudo apt install ./solidcraft-linux-x86_64.deb")
    );
    // From the apt repository: apt updates it, and Download opens the release page.
    let repo = InstallKind::Deb { repo: true };
    assert_eq!(repo.update_command(Some("solidcraft-linux-x86_64.deb")).as_deref(), Some("sudo apt update && sudo apt upgrade"));
    assert_eq!(r.download_url(&repo, "x86_64"), r.page);
    assert_eq!(InstallKind::WindowsMsi.update_command(None), None);
}

#[test]
fn release_answers_are_checked() {
    let r = release();
    assert_eq!((r.tag.as_str(), r.version(), r.assets.len()), ("v0.10.0", "0.10.0", 22));
    let bad = |v: Value| Release::parse(v.to_string().as_bytes()).is_err();
    assert!(bad(json!({"tag_name": "v0.11.0-rc.1", "prerelease": true})));
    assert!(bad(json!({"tag_name": "v0.11.0", "draft": true})));
    assert!(bad(json!({"tag_name": "nightly"})));
    assert!(Release::parse(b"<html>").is_err());
    // Links elsewhere are dropped: the page falls back to the releases page, foreign assets go.
    let r = Release::parse(
        json!({"tag_name": "v1.0.0", "html_url": "https://evil.example/x", "assets": [
            {"name": "solidcraft-windows-x64.msi", "browser_download_url": "https://evil.example/a.msi"},
            {"name": "solidcraft-windows-x86.msi", "browser_download_url": "https://github.com/bherbruck/solidcraft/releases/download/v1.0.0/solidcraft-windows-x86.msi"},
        ]})
        .to_string()
        .as_bytes(),
    )
    .unwrap();
    assert_eq!(r.page, RELEASES_PAGE);
    assert_eq!(r.assets.len(), 1);
    assert_eq!(r.name, "SolidCraft v1.0.0");
    // Huge notes are cut (on a character boundary).
    let r = Release::parse(json!({"tag_name": "v1.0.0", "body": "é".repeat(MAX_NOTES)}).to_string().as_bytes()).unwrap();
    assert!(r.notes.len() <= MAX_NOTES + 8 && r.notes.ends_with('…'));
}

#[test]
fn skip_and_remind_later() {
    let r = release();
    let mut m = Memo::default();
    let now = 1_800_000_000.0;
    assert!(m.offers(&r, "0.9.0", now));
    assert!(!m.offers(&r, "0.10.0", now));
    m.remind_later(now);
    assert!(!m.offers(&r, "0.9.0", now + 3600.0));
    assert!(m.offers(&r, "0.9.0", now + REMIND_DELAY_S + 1.0));
    m.skip(&r);
    assert!(!m.offers(&r, "0.9.0", now + REMIND_DELAY_S + 1.0), "a skipped version stays hidden");
    let mut next = r.clone();
    next.tag = "v0.11.0".into();
    assert!(m.offers(&next, "0.9.0", now + REMIND_DELAY_S + 1.0), "a later version shows again");
}

#[test]
fn every_launch_checks_and_the_open_app_checks_daily() {
    let mut m = Memo::default();
    let now = 1_800_000_000.0;
    assert!(m.due(now, true), "the first start checks");
    m.checked(now, &Ok(release()));
    // Started this morning, checked then: the next start checks again at once.
    assert!(m.due(now + 3600.0, true), "every start checks, whatever the daily schedule says");
    assert!(m.due(now + 5.0, true));
    // While it stays open: once a day.
    assert!(!m.due(now + 3600.0, false));
    assert!(m.due(now + CHECK_INTERVAL_S, false));
    assert!(m.due(now - 2.0 * CHECK_INTERVAL_S, false), "a clock set back doesn't block checks for days");
    // A failed check: the open app tries again an hour later; a new start checks anyway.
    m.checked(now, &Err(FetchError::Failed("offline".into())));
    assert!(!m.due(now + 60.0, false));
    assert!(m.due(now + RETRY_AFTER_FAILURE_S, false));
    assert!(m.due(now + 60.0, true));
}

#[test]
fn the_policy_interval_sets_the_hours_between_automatic_checks() {
    let now = 1_800_000_000.0;
    // Unset, and every value outside 1 to 168, is today's day.
    assert_eq!(check_interval_s(None), CHECK_INTERVAL_S);
    assert_eq!(check_interval_s(Some(24)), CHECK_INTERVAL_S);
    for bad in [0, 169, u32::MAX] {
        assert_eq!(check_interval_s(Some(bad)), CHECK_INTERVAL_S, "{bad}");
    }
    assert_eq!(check_interval_s(Some(1)), 3600.0);
    assert_eq!(check_interval_s(Some(168)), 168.0 * 3600.0);
    // A policy of 6 hours: the next check is six hours after a success, the start still checks.
    let six = check_interval_s(Some(6));
    let mut m = Memo::default();
    m.checked_every(now, &Ok(release()), six);
    assert_eq!(m.next_check, now + 6.0 * 3600.0);
    assert!(!m.due_every(now + 5.0 * 3600.0, false, six));
    assert!(m.due_every(now + 6.0 * 3600.0, false, six));
    assert!(m.due_every(now + 60.0, true, six), "the check at start stays");
    // Unset: exactly the day that checked() and due() always used.
    let mut unset = Memo::default();
    unset.checked_every(now, &Ok(release()), check_interval_s(None));
    let mut plain = Memo::default();
    plain.checked(now, &Ok(release()));
    assert_eq!(unset.next_check, plain.next_check);
    assert!(!unset.due_every(now + CHECK_INTERVAL_S - 1.0, false, check_interval_s(None)));
    assert!(unset.due_every(now + CHECK_INTERVAL_S, false, check_interval_s(None)));
    // A failure retries after an hour and a rate limit waits as GitHub says, whatever the interval.
    let week = check_interval_s(Some(168));
    m.checked_every(now, &Err(FetchError::Failed("offline".into())), week);
    assert_eq!(m.next_check, now + RETRY_AFTER_FAILURE_S);
    m.checked_every(now, &Err(FetchError::RateLimited { retry_after_s: 1800 }), week);
    assert_eq!(m.next_check, now + 1800.0);
    assert!(!m.due_every(now + 1700.0, true, week), "the rate limit holds at launch");
    // A next check further off than the interval (an earlier run's day, then a policy of 2 hours) is due.
    let mut old = Memo { next_check: now + CHECK_INTERVAL_S, ..Memo::default() };
    assert!(old.due_every(now, false, check_interval_s(Some(2))));
    old.next_check = now + 3600.0;
    assert!(!old.due_every(now, false, check_interval_s(Some(2))));
}

#[test]
fn the_policy_interval_reaches_the_scheduler_in_the_app() {
    let dir = scratch();
    let (feed, _version) = next_release_feed(&dir.0);
    let mut h = crate::scenario::Harness::new();
    h.app.policy = crate::policy::Policy::from_json(r#"{"UpdateCheckInterval": 6}"#);
    h.app.updater.feed = Some(feed);
    let now = unix_now();
    h.frame();
    assert_eq!(h.app.updater.status, Status::Checking, "the launch checks at once");
    wait_for_check(&mut h);
    let next = h.app.preferences.update.next_check;
    assert!(next > now + 6.0 * 3600.0 - 60.0 && next < now + 6.0 * 3600.0 + 600.0, "six hours later, not a day");
}

#[test]
fn the_rate_limit_holds_at_launch_too() {
    let mut m = Memo::default();
    let now = 1_800_000_000.0;
    m.checked(now, &Err(FetchError::RateLimited { retry_after_s: 1800 }));
    assert_eq!(m.rate_limited_until, now + 1800.0);
    for launch in [false, true] {
        assert!(!m.due(now + 1700.0, launch), "GitHub said to wait (launch: {launch})");
        assert!(m.due(now + 1800.0, launch));
    }
    // Absurd waits are capped at a day.
    m.checked(now, &Err(FetchError::RateLimited { retry_after_s: u64::MAX }));
    assert!(!m.due(now + 3600.0, true));
    assert!(m.due(now + CHECK_INTERVAL_S, false));
    // A clock set back more than a day doesn't keep the limit for days.
    assert!(m.due(now - 2.0 * CHECK_INTERVAL_S, true));
}

/// A fresh folder for a test's feed file, removed with it.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn scratch() -> Scratch {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("solidcraft-update-test-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    Scratch(dir)
}

/// A release one minor version past this build, as the `SOLIDCRAFT_UPDATE_FEED` file gives it.
fn next_release_feed(dir: &Path) -> (PathBuf, String) {
    let mut v = parse_version(current_version()).unwrap();
    v = semver::Version::new(v.major, v.minor + 1, 0);
    let path = dir.join("latest.json");
    let body = json!({
        "tag_name": format!("v{v}"),
        "name": format!("SolidCraft {v}"),
        "body": "## What's new\n\n- Faster rebuilds.",
        "html_url": format!("https://github.com/bherbruck/solidcraft/releases/tag/v{v}"),
        "assets": []
    });
    std::fs::write(&path, body.to_string()).unwrap();
    (path, v.to_string())
}

/// Frames until the check in flight has been collected.
fn wait_for_check(h: &mut crate::scenario::Harness) {
    for _ in 0..500 {
        h.frame();
        if h.app.updater.rx.is_none() && h.app.updater.status != Status::Checking {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    panic!("the update check didn't finish");
}

#[test]
fn a_new_launch_checks_even_when_the_last_check_was_today() {
    let dir = scratch();
    let (feed, version) = next_release_feed(&dir.0);
    let mut h = crate::scenario::Harness::new();
    // Yesterday's version was started and checked this morning: no check due until tomorrow.
    let now = unix_now();
    h.app.preferences.update.last_check = now - 3600.0;
    h.app.preferences.update.next_check = now + CHECK_INTERVAL_S - 3600.0;
    h.app.updater.feed = Some(feed);
    h.frame();
    assert_eq!(h.app.updater.status, Status::Checking, "the launch checks at once");
    wait_for_check(&mut h);
    assert_eq!(h.app.updater.release.as_ref().map(|r| r.version().to_string()), Some(version.clone()));
    assert!(h.app.preferences.update.next_check > now + CHECK_INTERVAL_S - 60.0, "the next check is a day later");
    // While the app stays open it doesn't ask again before then.
    h.frames(5);
    assert!(h.app.updater.rx.is_none() && h.app.updater.status == Status::Idle);
}

/// The window froze for good when the check's thread asked for a repaint while a frame read egui's
/// context inside its own read of it (the tab strip's `ctx.viewport_id()` inside `ctx.data`): the
/// inner read waited on the repaint, which waited on the outer read (#21091). No frame nests them.
#[test]
fn the_window_never_locks_its_context_inside_its_own_lock_while_a_check_runs() {
    let dir = scratch();
    let (feed, version) = next_release_feed(&dir.0);
    let (release, nested) = egui::Context::record_nested_locks(|| {
        let mut h = crate::scenario::Harness::new();
        h.app.updater.feed = Some(feed);
        h.frame();
        wait_for_check(&mut h);
        h.frames(3);
        h.app.updater.release.as_ref().map(|r| r.version().to_string())
    });
    assert_eq!(release, Some(version), "the check ran");
    assert!(nested.is_empty(), "{} nested context locks, the first:\n{}", nested.len(), nested.first().map_or("", String::as_str));
}

#[test]
fn turning_off_automatic_checks_stops_the_launch_check() {
    let dir = scratch();
    let (feed, _) = next_release_feed(&dir.0);
    let mut h = crate::scenario::Harness::new();
    h.app.preferences.check_updates = false;
    h.app.updater.feed = Some(feed);
    h.frames(3);
    assert_eq!(h.app.updater.status, Status::Idle);
    assert!(h.app.updater.release.is_none());
}

/// A computer whose administrator set `CheckForUpdates` to `on` (#10260).
fn update_policy(on: bool) -> crate::policy::Policy {
    crate::policy::Policy::from_json(&format!(r#"{{"CheckForUpdates": {}}}"#, u8::from(on)))
}

/// The person's own `check_updates`, as the preferences file keeps it under a policy.
fn saved_check_updates(app: &SolveApp) -> Option<bool> {
    serde_json::from_str::<serde_json::Value>(&app.prefs()).ok()?["preferences"]["check_updates"].as_bool()
}

#[test]
fn an_organizations_policy_turns_update_checks_off_whatever_the_preference_says() {
    let dir = scratch();
    let (feed, _) = next_release_feed(&dir.0);
    let mut h = crate::scenario::Harness::new();
    assert_eq!(h.app.policy, crate::policy::Policy::default(), "no policy unless the host loads one");
    h.app.preferences.check_updates = true;
    h.app.updater.feed = Some(feed);
    h.app.policy = update_policy(false);
    h.frames(3);
    assert!(!available(&mut h.app));
    assert_eq!(h.app.updater.status, Status::Idle);
    // Check now (Help, Preferences) asks nobody either.
    let ctx = h.ctx.clone();
    check_now(&mut h.app, &ctx);
    h.frames(3);
    assert!(h.app.updater.rx.is_none() && h.app.updater.release.is_none());
    assert!(!h.app.preferences.check_updates, "the policy's value is in force");
    assert_eq!(saved_check_updates(&h.app), Some(true), "the person's own choice is kept for when the policy goes");
}

#[test]
fn an_organizations_policy_keeps_update_checks_on_whatever_the_preference_says() {
    let dir = scratch();
    let (feed, version) = next_release_feed(&dir.0);
    let mut h = crate::scenario::Harness::new();
    h.app.preferences.check_updates = false;
    h.app.updater.feed = Some(feed);
    h.app.policy = update_policy(true);
    h.frame();
    wait_for_check(&mut h);
    assert_eq!(h.app.updater.release.as_ref().map(|r| r.version().to_string()), Some(version));
    assert_eq!(saved_check_updates(&h.app), Some(false), "the person's own choice is kept");
}

#[test]
fn a_setting_under_policy_shows_the_organizations_value_and_cannot_be_changed() {
    use egui::accesskit::{Role, Toggled};
    let _language = solidcraft_ui_text::scope("en");
    for on in [false, true] {
        let dir = scratch();
        let (feed, _) = next_release_feed(&dir.0);
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.language = "en".into();
        h.app.preferences.check_updates = !on;
        h.app.updater.feed = Some(feed);
        h.app.policy = update_policy(on);
        let reply = h.call("ui.prefs", json!({"open":"General"}));
        assert_eq!(
            reply["result"]["policy"],
            json!({"locked": ["check_updates"], "check_updates": on, "settings": {"check_updates": on}, "off": []}),
            "{reply}"
        );
        assert_eq!(reply["result"]["check_updates"], json!(!on), "the stored preference is reported as stored");
        crate::prefs::reveal_preference(&mut h, "prefs:check_updates");
        let tree = h.output.accesskit_update.as_ref().unwrap();
        let boxes: Vec<_> =
            tree.nodes.iter().filter(|(_, n)| n.role() == Role::CheckBox && n.label() == Some("Check at start and once a day")).collect();
        assert_eq!(boxes.len(), 1);
        assert!(boxes[0].1.is_disabled(), "policy {on}: the checkbox is locked");
        assert_eq!(boxes[0].1.toggled(), Some(if on { Toggled::True } else { Toggled::False }), "it shows the organization's value");
        assert!(h.widget("Set by your organization").is_some(), "the row says who set it");
        assert_eq!(h.widget("Your organization turned off update checks on this computer.").is_some(), !on);
        // The control channel cannot change it; sending back what it read is not a change.
        let refused = h.call("ui.prefs", json!({"check_updates": on}));
        assert_eq!(refused["ok"], json!(false), "{refused}");
        assert!(refused["error"].as_str().unwrap().contains("set by your organization's policy"), "{refused}");
        assert_eq!(h.call("ui.prefs", json!({"check_updates": !on}))["ok"], json!(true));
        assert_eq!(h.app.preferences.check_updates, on, "the policy's value stays in force");
        assert_eq!(saved_check_updates(&h.app), Some(!on));
        // Restore page defaults leaves it too: the person's choice outlives the policy.
        assert_eq!(h.call("ui.prefs", json!({"button":"defaults"}))["ok"], json!(true));
        assert_eq!(h.app.preferences.check_updates, on);
        assert_eq!(saved_check_updates(&h.app), Some(!on), "policy {on}: defaults keep the stored choice");
    }
    // Without a policy the reply names none, and the setting changes as before.
    let mut h = crate::scenario::Harness::new();
    let reply = h.call("ui.prefs", json!({"check_updates": false}));
    assert_eq!(reply["ok"], json!(true));
    assert!(reply["result"].get("policy").is_none());
    assert!(!h.app.preferences.check_updates);
}

#[test]
fn help_menu_checks_with_automatic_checks_off_and_offers_installation() {
    let dir = scratch();
    let (feed, version) = next_release_feed(&dir.0);
    let mut h = crate::scenario::Harness::new();
    h.app.preferences.check_updates = false;
    h.app.preferences.update.skipped = format!("v{version}");
    h.app.preferences.update.remind_after = unix_now() + REMIND_DELAY_S;
    h.app.updater.feed = Some(feed);
    h.app.updater.kind = Some(InstallKind::MacApp("/Applications/SolidCraft.app".into()));
    h.app.updater.managed = Some(None);
    h.app.services.http_get = Some(Arc::new(|_| panic!("the check must use the test feed")));
    h.app.services.http_download = Some(Arc::new(|_, _, _| panic!("offering an update must not install it")));
    h.app.help.menu = true;
    h.frames(2);
    let [x, y] = h.widget("Check for updates").expect("the Help menu has an update check");
    h.call("ui.click", json!({"x": x, "y": y}));
    wait_for_check(&mut h);
    h.frames(2);
    assert!(!h.app.help.menu);
    assert!(h.app.updater.open);
    assert!(h.app.preferences.update.skipped.is_empty());
    assert_eq!(h.app.preferences.update.remind_after, 0.0);
    assert!(h.widget(&format!("SolidCraft {version} is available")).is_some());
    assert!(h.widget("Download and verify").is_some(), "the macOS download is offered immediately");
    assert!(h.app.updater.job.is_none());
}

/// Hold an automatic check at its result channel so the manual request can join it without
/// a second HTTP request or a wall-clock race.
fn pending_check() -> (crate::scenario::Harness, std::sync::mpsc::Sender<Result<Release, FetchError>>) {
    let mut h = crate::scenario::Harness::new();
    h.app.preferences.check_updates = false;
    h.app.updater.kind = Some(InstallKind::WindowsMsi);
    h.app.services.http_get = Some(Arc::new(|_| panic!("do not start a second check")));
    let (tx, rx) = std::sync::mpsc::channel();
    h.app.updater.rx = Some((rx, false));
    h.app.updater.status = Status::Checking;
    (h, tx)
}

#[test]
fn help_check_shows_progress_and_up_to_date_then_closes() {
    let (mut h, tx) = pending_check();
    h.call("ui.help", json!({"item": "updates"}));
    assert!(h.app.updater.open);
    assert!(h.app.updater.rx.as_ref().unwrap().1, "the in-flight automatic check becomes manual");
    assert!(h.widget("Checking…").is_some());
    let release = Release::parse(
        json!({"tag_name": format!("v{}", comparable(&parse_version(current_version()).unwrap())), "assets": []}).to_string().as_bytes(),
    )
    .unwrap();
    tx.send(Ok(release)).unwrap();
    h.frames(2);
    assert_eq!(h.app.updater.status, Status::UpToDate);
    assert!(h.widget("SolidCraft is up to date.").is_some());
    assert!(h.widget("Download in web browser").is_none() && h.widget("Update now").is_none());
    let [x, y] = h.widget("Close").unwrap();
    h.call("ui.click", json!({"x": x, "y": y}));
    assert!(!h.app.updater.open);
    // Reopening during the cooldown still shows the result, without another request.
    h.app.updater.last_manual = unix_now();
    h.call("ui.help", json!({"item": "updates"}));
    assert!(h.widget("SolidCraft is up to date.").is_some());
    assert!(h.app.updater.rx.is_none());
}

#[test]
fn help_check_reports_network_errors_and_rate_limits_in_the_window() {
    for error in [FetchError::Failed("offline".into()), FetchError::RateLimited { retry_after_s: 3600 }] {
        let (mut h, tx) = pending_check();
        h.call("ui.help", json!({"item": "updates"}));
        tx.send(Err(error.clone())).unwrap();
        h.frames(2);
        assert_eq!(h.app.updater.status, Status::Failed(error.to_string()));
        assert!(h.widget(&format!("Couldn't check: {error}")).is_some());
        assert!(h.widget("SolidCraft is up to date.").is_none());
        if matches!(error, FetchError::RateLimited { .. }) {
            h.call("ui.help", json!({"item": "updates"}));
            assert!(h.app.updater.rx.is_none(), "the server's rate limit is honoured");
            assert!(matches!(h.app.updater.status, Status::Failed(_)));
        }
    }
}

#[test]
fn help_check_result_follows_the_selected_language() {
    let (mut h, tx) = pending_check();
    h.call("ui.prefs", json!({"language": "de"}));
    h.call("ui.help", json!({"item": "updates"}));
    let release = Release::parse(json!({"tag_name": current_version(), "assets": []}).to_string().as_bytes()).unwrap();
    tx.send(Ok(release)).unwrap();
    h.frames(2);
    assert!(h.widget("SolidCraft ist aktuell.").is_some());
    for (language, title, message) in [
        ("fr", "Rechercher des mises à jour", "SolidCraft est à jour."),
        ("ja", "アップデートを確認", "SolidCraft は最新です。"),
        ("zh-TW", "檢查更新", "SolidCraft 已是最新版本。"),
    ] {
        h.call("ui.prefs", json!({"language": language}));
        assert!(h.widget(title).is_some(), "the window title follows {language}");
        assert!(h.widget(message).is_some(), "the result follows {language}");
        assert!(h.widget("SolidCraft is up to date.").is_none());
    }
}

#[test]
fn help_check_explains_when_checks_are_unavailable() {
    let mut h = crate::scenario::Harness::new();
    h.app.updater.off = true;
    h.call("ui.help", json!({"item": "updates"}));
    assert!(h.widget("Update checks are not available for this installation.").is_some());
    assert!(h.widget("SolidCraft is up to date.").is_none());
    assert!(h.app.updater.rx.is_none());
}

#[test]
fn closing_a_manual_check_does_not_reopen_it_when_an_update_arrives() {
    let (mut h, tx) = pending_check();
    h.call("ui.help", json!({"item": "updates"}));
    let [x, y] = h.widget("Close").unwrap();
    h.call("ui.click", json!({"x": x, "y": y}));
    assert!(!h.app.updater.open);
    let release = Release::parse(br#"{"tag_name":"v999.0.0","assets":[]}"#).unwrap();
    tx.send(Ok(release)).unwrap();
    h.frames(2);
    assert!(!h.app.updater.open);
    assert!(offered(&h.app).is_some(), "the update remains available from the title bar");
}

/// #30323: the window rests in every state of the updater. A download's progress draws it once a
/// second, not ten times: one frame of the software renderer can take every core of an old
/// processor for most of a second.
#[test]
fn the_updater_lets_the_window_rest() {
    let dir = scratch();
    let dmg = dir.0.join("SolidCraft.dmg");
    std::fs::write(&dmg, b"dmg").unwrap();
    let mut h = windows_update_offer("- Faster rebuilds.\n");
    let progress = Arc::new(install::Progress::default());
    progress.total.store(141_000_704, std::sync::atomic::Ordering::Relaxed);
    let (_job, rx) = std::sync::mpsc::channel();
    let (_check, checked) = std::sync::mpsc::channel();
    let mut report = Vec::new();
    for page in ["home", "design"] {
        h.app.home.open = page == "home";
        if page == "design" {
            h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        }
        let restart = install::Outcome::Restart("solidcraft".into());
        let installer = install::Outcome::Installer("msiexec".into(), Vec::new());
        for (state, open, installed, status) in [
            ("offered", false, None, Status::Idle),
            ("offer", true, None, Status::Idle),
            ("failed", true, Some(Err("offline".to_string())), Status::Idle),
            ("restart", true, Some(Ok(restart)), Status::Idle),
            ("installer", true, Some(Ok(installer)), Status::Idle),
            ("disk image", true, Some(Ok(install::Outcome::DmgReady(dmg.clone()))), Status::Idle),
            ("checking", true, None, Status::Checking),
            ("check failed", true, None, Status::Failed("offline".into())),
        ] {
            h.app.updater.open = open;
            h.app.updater.installed = installed;
            h.app.updater.status = status;
            h.frames_at_rest(30.0, 0.0);
            report.push((page, state, h.frames_at_rest(10.0, 0.0)));
        }
        h.app.updater.status = Status::Idle;
    }
    h.app.updater.installed = None;
    h.app.updater.rx = Some((checked, false));
    h.app.updater.status = Status::Checking;
    h.frames_at_rest(30.0, 0.0);
    report.push(("design", "check running", h.frames_at_rest(10.0, 0.0)));
    h.app.updater.rx = None;
    h.app.updater.status = Status::Idle;
    h.app.updater.job = Some((rx, progress.clone()));
    h.app.updater.open = false;
    h.frames_at_rest(30.0, 0.0);
    report.push(("design", "downloading, window closed", h.frames_at_rest(10.0, 0.0)));
    h.app.updater.open = true;
    h.frames_at_rest(30.0, 0.0);
    let downloading = h.frames_at_rest(10.0, 0.0);
    println!("frames in 10 s at rest: {report:?}, downloading {downloading}");
    for (page, state, drawn) in report {
        assert!(drawn <= 4, "{page}, {state}: {drawn} frames in 10 s at rest");
    }
    assert!((8..=12).contains(&downloading), "downloading: {downloading} frames in 10 s");
    // The progress still comes in by itself.
    progress.done.store(74 << 20, std::sync::atomic::Ordering::Relaxed);
    h.frames_at_rest(1.5, 0.0);
    assert!(h.widget("Downloading and verifying… 74.0 of 134.5 MB").is_some());
}

#[test]
fn help_check_keeps_an_active_installation_on_screen() {
    let (mut h, dir) = open_update_window(None);
    let (_tx, rx) = std::sync::mpsc::channel();
    h.app.updater.job = Some((rx, Arc::new(install::Progress::default())));
    h.app.updater.open = false;
    h.call("ui.help", json!({"item": "updates"}));
    assert!(h.app.updater.open && h.app.updater.job.is_some());
    assert!(h.app.updater.rx.is_none());
    assert!(h.widget("Cancel").is_some());
    drop(dir);
}

#[test]
fn the_title_bar_offers_the_new_version_and_opens_the_update_window() {
    let dir = scratch();
    let (feed, version) = next_release_feed(&dir.0);
    let mut h = crate::scenario::Harness::new();
    let report = crate::scenario::rect_of("titlebar:report").unwrap();
    assert!(crate::scenario::rect_of("titlebar:update").is_none(), "nothing offered before a check");
    h.app.updater.feed = Some(feed);
    h.frame();
    wait_for_check(&mut h);
    h.frames(2);
    // The transient Update pill follows the saved End items, rather than preceding Assistant.
    let label = format!("Update to {version}");
    let at = h.widget(&label).unwrap_or_else(|| panic!("no `{label}` in the title bar"));
    let pill = crate::scenario::rect_of("titlebar:update").unwrap();
    assert!(pill.contains(egui::pos2(at[0] as f32, at[1] as f32)));
    let version_rect = crate::scenario::rect_of("titlebar:version").unwrap();
    assert!((pill.left() - version_rect.right() - crate::ui_kit::app_bar_layout::application::GAP).abs() < 0.5);
    assert!((pill.center().y - report.center().y).abs() < 1.0 && pill.height() <= report.height());
    let shifted_report = crate::scenario::rect_of("titlebar:report").unwrap();
    assert_eq!(shifted_report.size(), report.size(), "adding a transient keeps the Report control's size");
    assert!(!shifted_report.intersects(pill), "End-stack neighbours move aside for the update pill");
    assert!(!h.app.updater.open, "no window pops up by itself");
    assert!(crate::scenario::rect_of("update:window").is_none());
    // Clicking it opens the Update window (not a modal: the bar stays usable).
    h.call("ui.click", json!({"x": pill.center().x, "y": pill.center().y}));
    h.frames(2);
    assert!(h.app.updater.open);
    assert!(h.widget("Skip this version").is_some() && h.widget("Remind me later").is_some());
    // Remind me later hides the pill.
    let later = h.widget("Remind me later").unwrap();
    h.call("ui.click", json!({"x": later[0], "y": later[1]}));
    h.frames(2);
    assert!(!h.app.updater.open);
    assert!(h.widget(&label).is_none(), "Remind me later hides it");
}

/// #18688: the first update offer and the community links have distinct hit
/// regions in the measured application-bar layout, including at narrower widths.
#[test]
fn an_update_notice_never_overlaps_community_links_or_document_tabs() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.preferences.check_updates = false;
    h.app.preferences.show_donate_button = true;
    h.app.preferences.show_discord_button = true;
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
    h.call("ui.resize", json!({"width":1920,"height":720}));
    assert!(crate::scenario::rect_of("titlebar:update").is_none());

    h.app.updater.release = Some(Release::parse(br#"{"tag_name":"v999.0.0","assets":[]}"#).unwrap());
    assert!(offered(&h.app).is_some());
    // Check the first actual update-offer frame; the registry is reset each frame.
    h.frame();

    for width in [1920.0, 1500.0, 1280.0, 1200.0, 1000.0, 850.0] {
        if width != 1920.0 {
            h.call("ui.resize", json!({"width":width,"height":720}));
        }
        let rect = crate::scenario::rect_of;
        if width == 1920.0 {
            assert!(rect("titlebar:update").is_some(), "wide title bar has a visible update offer");
        }
        let visible: Vec<_> = ["titlebar:kofi", "titlebar:discord", "titlebar:update", "titlebar:report", "titlebar:version", "titlebar:assistant"]
            .into_iter()
            .filter_map(|id| rect(id).map(|bounds| (id, bounds)))
            .collect();
        for (i, (a, ra)) in visible.iter().enumerate() {
            for (b, rb) in visible.iter().skip(i + 1) {
                assert!(!ra.intersects(*rb), "{width}: {a} overlaps {b}: {ra:?}, {rb:?}");
            }
        }
        if let Some(tab) = rect("tab:design:0") {
            for (id, bounds) in &visible {
                assert!(!tab.intersects(*bounds), "{width}: document tab overlaps {id}: {tab:?}, {bounds:?}");
            }
        }
    }
}

fn windows_update_offer(notes: &str) -> crate::scenario::Harness {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.preferences.check_updates = false;
    h.app.updater.kind = Some(InstallKind::WindowsMsi);
    h.app.updater.managed = Some(None);
    h.app.services.http_get = Some(Arc::new(|_| panic!("the offer must not fetch anything")));
    h.app.services.http_download = Some(Arc::new(|_, _, _| panic!("do not install in this test")));
    h.app.updater.release = Some(Release::parse(json!({"tag_name":"v999.0.0","body":notes,"assets":[]}).to_string().as_bytes()).unwrap());
    h.app.updater.open = true;
    h
}

#[test]
fn russian_update_actions_fit_when_the_window_is_narrow() {
    let notes = "- Confirm the full footer stays visible even with a long list of release notes.\n".repeat(28);
    for (width, action) in [(449, "cancel"), (220, "apply")] {
        let mut h = windows_update_offer(&notes);
        h.app.preferences.language = "ru".into();
        h.call("ui.resize", json!({"width":width,"height":365}));
        h.frames(3);
        let footer = crate::scenario::rect_of("dialog:footer").unwrap();
        let window = crate::scenario::rect_of("update:window").unwrap();
        let screen = h.ctx.content_rect();
        assert!(screen.contains_rect(footer) && window.contains_rect(footer), "{width}: footer {footer:?} is visible in {window:?}");
        for (key, label) in
            [("dialog:ok", "Установить (закроет SolidCraft)"), ("dialog:apply", "Пропустить эту версию"), ("dialog:cancel", "Напомнить позже")]
        {
            let target = crate::scenario::rect_of(key).unwrap();
            assert!(footer.contains_rect(target), "{width}: {label} target {target:?} in {footer:?}");
            let paint = h.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text == label => Some((shape.clip_rect, text.visual_bounding_rect())),
                _ => None,
            });
            let (clip, label_rect) = paint.unwrap_or_else(|| panic!("{width}: {label} is painted"));
            assert!(clip.contains_rect(label_rect) && footer.contains_rect(label_rect), "{width}: {label} {label_rect:?} clipped to {clip:?}");
        }
        let point = crate::scenario::rect_of(&format!("dialog:{action}")).unwrap().center();
        h.call("ui.click", json!({"x":point.x,"y":point.y}));
        assert!(!h.app.updater.open);
        if action == "apply" {
            assert_eq!(h.app.preferences.update.skipped, "999.0.0");
        } else {
            assert!(h.app.preferences.update.remind_after > 0.0);
            assert!(h.app.preferences.update.skipped.is_empty());
        }
    }
}

#[test]
fn release_note_pr_numbers_are_painted_once_and_keep_their_link() {
    let target = "https://github.com/tangency-labs/solidcraft/pull/16906";
    let mut h = windows_update_offer(&format!("- Faster rebuilds by somebody in {target}."));
    h.frames(3);
    let mut labels = h.shapes.iter().filter_map(|shape| match &shape.shape {
        egui::Shape::Text(text) if text.galley.job.text.contains("#16906") => Some(&text.galley.job),
        _ => None,
    });
    let label = labels.next().expect("the release note shows its PR number");
    assert!(labels.next().is_none(), "the PR number is painted only once");
    assert_eq!(label.text, "#16906");
    assert!(label.sections.iter().all(|section| section.format.color == Tokens::get().accent), "the link uses the theme accent");
    let [x, y] = h.widget("#16906").expect("the visible PR number is a native link");
    h.call("ui.click", json!({"x":x,"y":y}));
    assert_eq!(h.take_opened(), [target]);
}

#[test]
fn the_pill_shortens_in_a_narrow_title_bar() {
    let dir = scratch();
    let (feed, version) = next_release_feed(&dir.0);
    let mut h = crate::scenario::Harness::new();
    h.app.updater.feed = Some(feed);
    h.frame();
    wait_for_check(&mut h);
    let wide = crate::scenario::rect_of("titlebar:update").unwrap();
    let label = format!("Update to {version}");
    assert!(h.widget(&label).is_some());
    // Narrower and narrower: the pill never grows or overlaps Report a bug, and its label gives
    // way (to "Update", then the icon alone) before the document tabs run out of room.
    let mut last = wide.width();
    let mut shortened = false;
    for width in [1000.0, 800.0, 700.0, 600.0, 520.0, 440.0] {
        h.call("ui.resize", json!({"width": width, "height": 600}));
        h.frames(3);
        // Report a bug itself may now sit behind the More menu in a very narrow bar.
        let report = crate::scenario::rect_of("titlebar:report");
        // Icon alone, it keeps the full text for screen readers.
        let pill = crate::scenario::rect_of("titlebar:update").filter(|_| h.widget(&label).is_some() || h.widget("Update").is_some());
        if let Some(p) = pill {
            assert!(p.width() <= last + 0.5, "at {width}: {p:?} grew from {last}");
            if let Some(report) = report {
                // Saved-list End order puts the transient after Report, so check separation in either direction.
                assert!(!p.intersects(report), "at {width}: {p:?} overlaps Report a bug {report:?}");
            }
            last = p.width();
        }
        shortened |= pill.is_none_or(|p| p.width() < wide.width());
        if width == 1000.0 {
            // The bar now gives parts up only when they do not fit: at 1000 the full label still has room.
            assert!(h.widget(&label).is_some(), "the full label still fits at 1000");
        }
    }
    assert!(shortened, "the long label gives way in a narrow bar");
}

/// Update, Donate and Discord are one kind of chip: the same height in both panel layouts, never
/// crossing each other or Report a bug, at a wide and at narrow window widths.
#[test]
fn the_update_chip_matches_the_link_chips_in_both_layouts() {
    let dir = scratch();
    let (feed, _) = next_release_feed(&dir.0);
    let mut h = crate::scenario::Harness::new();
    h.app.updater.feed = Some(feed);
    h.frame();
    wait_for_check(&mut h);
    let mut seen = Vec::new();
    for layout in ["floating", "docked"] {
        h.call("ui.set", json!({"layout": layout}));
        for width in [1920.0, 1280.0, 1024.0, 900.0] {
            h.call("ui.resize", json!({"width": width, "height": 720}));
            h.frames(3);
            let chips: Vec<_> = ["titlebar:update", "titlebar:kofi", "titlebar:discord", "titlebar:report"]
                .into_iter()
                .filter_map(|name| crate::scenario::rect_of(name).map(|r| (name, r)))
                .collect();
            assert!(chips.iter().any(|(n, _)| *n == "titlebar:update"), "{layout} {width}: Update is on the bar");
            if width == 1920.0 {
                for name in ["titlebar:kofi", "titlebar:discord"] {
                    assert!(chips.iter().any(|(n, _)| *n == name), "{layout} {width}: {name} is on the bar");
                }
            }
            for (name, r) in &chips {
                assert_eq!(r.height(), solidcraft_ui_kit::app_bar::PILL_HEIGHT, "{layout} {width}: {name} {r:?}");
                for (other, o) in &chips {
                    assert!(name == other || !r.intersects(*o), "{layout} {width}: {name} {r:?} crosses {other} {o:?}");
                }
            }
            seen.push((width as u32, chips));
        }
    }
    // The bar draws the chips the same way in either panel layout.
    let (floating, docked) = seen.split_at(4);
    assert_eq!(floating, docked);
}

#[test]
fn the_memo_survives_with_the_preferences() {
    let mut p = crate::prefs::Prefs::default();
    assert!(p.check_updates);
    p.update.skipped = "0.10.0".into();
    p.update.remind_after = 5.0;
    let back: crate::prefs::Prefs = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
    assert_eq!(back, p);
    // Older preferences without these fields load with the defaults.
    let old: crate::prefs::Prefs = serde_json::from_str(r#"{"theme":"light"}"#).unwrap();
    assert!(old.check_updates && old.update == Memo::default());
}

#[test]
fn release_notes_read_as_markdown() {
    let md = "## What's new\n\n**Why 0.10:** a minor\nbump.\n\n- **Surface tools.** Revolve and `solidcraft-cli mcp`\n  continued ([#925](https://x/925)).\n  - nested\n* Fix by @a in https://github.com/bherbruck/solidcraft/pull/1064\n\nSee https://example.com/x.";
    let b = parse_markdown(md);
    assert_eq!(b.first(), Some(&Block::Heading(vec![Span::Text("What's new".into())])));
    assert_eq!(b.get(1), Some(&Block::Paragraph(vec![Span::Strong("Why 0.10:".into()), Span::Text(" a minor bump.".into())])));
    assert_eq!(
        b.get(2),
        Some(&Block::Item(
            0,
            vec![
                Span::Strong("Surface tools.".into()),
                Span::Text(" Revolve and ".into()),
                Span::Code("solidcraft-cli mcp".into()),
                Span::Text(" continued (".into()),
                Span::Link { text: "#925".into(), url: Some("https://x/925".into()) },
                Span::Text(").".into()),
            ]
        ))
    );
    assert_eq!(b.get(3), Some(&Block::Item(1, vec![Span::Text("nested".into())])));
    assert_eq!(
        b.get(4),
        Some(&Block::Item(
            0,
            vec![
                Span::Text("Fix by @a in ".into()),
                Span::Link { text: "#1064".into(), url: Some("https://github.com/bherbruck/solidcraft/pull/1064".into()) }
            ]
        ))
    );
    assert_eq!(b.get(5), Some(&Block::Paragraph(vec![Span::Text("See https://example.com/x.".into())])));
    assert_eq!(
        parse_markdown("<details>\n<summary>Install</summary>\n\nText\n\n</details>"),
        vec![Block::Heading(vec![Span::Text("Install".into())]), Block::Paragraph(vec![Span::Text("Text".into())])]
    );
    assert_eq!(
        parse_markdown("Before\n<details>\n<summary> **Install** </summary>  \n- Text\n</details>\n## Changes\nAfter"),
        vec![
            Block::Paragraph(vec![Span::Text("Before".into())]),
            Block::Heading(vec![Span::Strong("Install".into())]),
            Block::Item(0, vec![Span::Text("Text".into())]),
            Block::Heading(vec![Span::Text("Changes".into())]),
            Block::Paragraph(vec![Span::Text("After".into())]),
        ]
    );
    // Unclosed markers and odd input show as written, without panicking.
    for s in ["**open", "`tick", "[a](b", "[a]", "#", "- ", "é**", "https://github.com/", "**[x](y)**"] {
        let _ = parse_markdown(s);
    }
    assert_eq!(inline("**[x](y)**"), vec![Span::Strong("x".into())]);
}

#[test]
fn a_pipe_table_reads_as_one_entry_per_row() {
    let md = "## Files\n\n| File | Author | Licence |\n|---|---|---|\n| a.png | `cargo xtask` | MIT |\n| b.svg | | [CC0](https://x/cc0) |\n\nAfter.";
    let b = parse_markdown(md);
    let text = |s: &str| vec![Span::Text(s.into())];
    assert_eq!(b.len(), 5, "{b:?}");
    assert_eq!(b.get(1), Some(&Block::Row { header: true, cells: vec![text("File"), text("Author"), text("Licence")] }));
    assert_eq!(b.get(2), Some(&Block::Row { header: false, cells: vec![text("a.png"), vec![Span::Code("cargo xtask".into())], text("MIT")] }));
    assert_eq!(b.get(4), Some(&Block::Paragraph(text("After."))));
    // A row reads as its first cell in bold, then the others between dots; an empty cell drops out.
    let Some(Block::Row { header, cells }) = b.get(3) else { panic!("{b:?}") };
    assert_eq!(
        row_spans(cells, *header),
        vec![Span::Strong("b.svg".into()), Span::Text(" · ".into()), Span::Link { text: "CC0".into(), url: Some("https://x/cc0".into()) }]
    );
    let Some(Block::Row { header, cells }) = b.get(1) else { panic!("{b:?}") };
    assert_eq!(
        row_spans(cells, *header),
        vec![
            Span::Text("File".into()),
            Span::Text(" · ".into()),
            Span::Text("Author".into()),
            Span::Text(" · ".into()),
            Span::Text("Licence".into())
        ]
    );
    for s in ["|", "||", "|---|", "| a", "|-|-", "| é |"] {
        let _ = parse_markdown(s);
    }
}

/// #2943: a release note's links keep where they go, so the window can open them; only web
/// addresses are kept (a relative or other link shows as text that opens nothing).
#[test]
fn release_note_links_keep_their_web_targets() {
    let spans = inline("[guide](https://docs.solidcraft.io/guide) and [file](file:///etc/passwd) and [rel](../x)");
    let links: Vec<(String, Option<String>)> =
        spans.into_iter().filter_map(|s| if let Span::Link { text, url } = s { Some((text, url)) } else { None }).collect();
    assert_eq!(links, vec![("guide".into(), Some("https://docs.solidcraft.io/guide".into())), ("file".into(), None), ("rel".into(), None)]);
}

#[test]
fn releases_under_either_owner_are_accepted() {
    let parse = |owner: &str| {
        let base = format!("https://github.com/{owner}/releases");
        Release::parse(
            json!({"tag_name": "v1.0.0", "html_url": format!("{base}/tag/v1.0.0"), "assets": [
                {"name": "solidcraft-windows-x64.msi", "browser_download_url": format!("{base}/download/v1.0.0/solidcraft-windows-x64.msi")},
            ]})
            .to_string()
            .as_bytes(),
        )
        .unwrap()
    };
    for owner in ["bherbruck/solidcraft", "tangency-labs/solidcraft"] {
        let r = parse(owner);
        assert_eq!(r.page, format!("https://github.com/{owner}/releases/tag/v1.0.0"));
        assert_eq!(r.assets.len(), 1, "{owner}");
    }
    // Any other owner, repository, host or scheme is dropped.
    for owner in ["evil/solidcraft", "tangency-labs/solidcraft-evil", "tangency-labs.evil/solidcraft", "bherbruck/other"] {
        let r = parse(owner);
        assert_eq!(r.page, RELEASES_PAGE, "{owner}");
        assert!(r.assets.is_empty(), "{owner}");
    }
    assert!(!is_release_url("http://github.com/tangency-labs/solidcraft/releases/x"));
    assert!(!is_release_url("https://github.com.evil.example/tangency-labs/solidcraft/releases/x"));
    assert!(!is_release_url("https://github.com/tangency-labs/solidcraft/issues/1"));
}

#[test]
fn the_version_links_to_its_release_notes() {
    // A release build opens the page of its own release; stable, candidate and nightly tags all exist.
    for v in ["0.17.0", "0.21.0-rc.2", "0.20.0-nightly.20261023.69.1"] {
        assert_eq!(release_notes_url(v, true), format!("https://github.com/tangency-labs/solidcraft/releases/tag/v{v}"));
    }
    // A development build has no release of its own: the release history, which is what the issue asks for.
    assert_eq!(release_notes_url("0.17.0", false), "https://github.com/tangency-labs/solidcraft/releases");
    // Anything that is not a version never ends up in a URL.
    assert_eq!(release_notes_url("0.1/../../x", true), "https://github.com/tangency-labs/solidcraft/releases");
}

#[test]
fn unavailable_preferences_show_disabled_update_controls_and_real_values() {
    use egui::accesskit::{Role, Toggled};
    let _language = solidcraft_ui_text::scope("en");
    for kind in [InstallKind::Dev, InstallKind::Web, InstallKind::Flatpak("io.solidcraft.SolidCraft".into())] {
        for checked in [false, true] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.preferences.language = "en".into();
            h.app.preferences.check_updates = checked;
            h.app.updater.kind = Some(kind.clone());
            h.app.updater.feed = None;
            assert!(!available(&mut h.app));
            let memo = h.app.preferences.update.clone();
            let launch_checked = h.app.updater.launch_checked;
            let last_manual = h.app.updater.last_manual;
            h.call("ui.prefs", json!({"open":"General"}));
            crate::prefs::reveal_preference(&mut h, "prefs:check_updates");
            let body = crate::scenario::rect_of("prefs:page_body").unwrap();
            let button = crate::scenario::rect_of("prefs:check_now").unwrap();
            assert!(body.contains_rect(button));
            assert!(body.contains_rect(crate::scenario::rect_of("prefs:check_updates").unwrap()));
            let tree = h.output.accesskit_update.as_ref().unwrap();
            for (label, role) in [("Check now", Role::Button), ("Check at start and once a day", Role::CheckBox)] {
                let controls: Vec<_> = tree.nodes.iter().filter(|(_, node)| node.role() == role && node.label() == Some(label)).collect();
                assert_eq!(controls.len(), 1, "{kind:?}: one {label} control");
                assert!(controls[0].1.is_disabled(), "{kind:?}: {label} is disabled");
                if role == Role::CheckBox {
                    assert_eq!(controls[0].1.toggled(), Some(if checked { Toggled::True } else { Toggled::False }));
                }
            }
            let reason = solidcraft_ui_text::tr_by_id("update.check_unavailable");
            assert_eq!(tree.nodes.iter().filter(|(_, node)| node.role() == Role::Label && node.value() == Some(reason)).count(), 1);
            let texts: Vec<_> = h
                .shapes
                .iter()
                .filter_map(|shape| if let egui::Shape::Text(text) = &shape.shape { Some(text.galley.text()) } else { None })
                .collect();
            assert!(texts.contains(&reason), "{kind:?}: the unavailable reason is painted");
            assert!(h.widget("Up to date").is_none(), "unavailability is not a successful check");
            let note = match &kind {
                InstallKind::Web => solidcraft_ui_text::tr_by_id("update.prefs_web").to_string(),
                InstallKind::Flatpak(id) => tr!("update.prefs_flatpak", version = current_version(), command = &format!("flatpak update {id}")),
                _ => tr!("update.prefs_dev", version = current_version()),
            };
            assert!(
                tree.nodes.iter().any(|(_, node)| node.role() == Role::Button && node.label() == Some(note.as_str()) && !node.is_disabled()),
                "the platform help stays accessible as an enabled help button"
            );
            assert!(!texts.contains(&note.as_str()), "the longer explanation stays behind the help icon");
            assert!(crate::scenario::rect_of("prefs:updates_help").is_some());
            h.step(&json!({"click":{"handle":"prefs:check_now"}})).unwrap();
            h.step(&json!({"widget":"Check at start and once a day"})).unwrap();
            assert_eq!(h.app.preferences.check_updates, checked);
            assert_eq!(h.app.preferences.update, memo);
            assert_eq!(h.app.updater.status, Status::Idle);
            assert_eq!(h.app.updater.launch_checked, launch_checked);
            assert_eq!(h.app.updater.last_manual, last_manual);
            assert!(h.app.updater.rx.is_none() && h.app.updater.job.is_none() && h.app.updater.release.is_none());
            assert!(!h.app.updater.open, "attempting the disabled action does not open the checker");
        }
    }
}

#[test]
fn general_updates_show_real_status_and_time_and_check_now_uses_the_existing_feed() {
    let dir = scratch();
    let (feed, version) = next_release_feed(&dir.0);
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.preferences.language = "en".into();
    h.app.preferences.check_updates = false;
    h.app.preferences.update.last_check = 1_700_000_000.0;
    h.app.updater.feed = Some(feed);
    h.app.updater.kind = Some(InstallKind::WindowsMsi);
    h.app.updater.managed = Some(None);
    h.app.updater.status = Status::UpToDate;
    h.call("ui.prefs", json!({"open":"General"}));
    crate::prefs::reveal_preference(&mut h, "prefs:check_now");
    let tree = h.output.accesskit_update.as_ref().unwrap();
    for (label, role) in [("Check now", egui::accesskit::Role::Button), ("Check at start and once a day", egui::accesskit::Role::CheckBox)] {
        let controls: Vec<_> = tree.nodes.iter().filter(|(_, node)| node.role() == role && node.label() == Some(label)).collect();
        assert_eq!(controls.len(), 1);
        assert!(!controls[0].1.is_disabled(), "available update controls stay enabled");
        if role == egui::accesskit::Role::CheckBox {
            assert_eq!(controls[0].1.toggled(), Some(egui::accesskit::Toggled::False));
        }
    }
    let checked = tr!("prefs.general.last_check", time = &solidcraft_engine::crash::utc(1_700_000_000));
    assert!(h.widget(&checked).is_some(), "the persisted check time is shown");
    let button = crate::scenario::rect_of("prefs:check_now").unwrap();
    h.step(&json!({"click":[button.center().x, button.center().y]})).unwrap();
    wait_for_check(&mut h);
    assert_eq!(h.app.updater.release.as_ref().map(|r| r.version().to_string()), Some(version));
    assert!(h.app.preferences.update.last_check > 1_700_000_000.0);
    assert!(!h.app.preferences.check_updates, "a manual check keeps the schedule preference");
}

fn no_env(_: &str) -> Option<String> {
    None
}

fn record(path: &str) -> Vec<u8> {
    json!({"apps": {"solidcraft": {"version": "0.25.1", "kind": "AppImage", "path": path, "installed_at": 1}}}).to_string().into_bytes()
}

#[test]
fn the_variable_names_the_manager() {
    let nothing = |_: &Path| None;
    let kind = InstallKind::LinuxTarball;
    let with = |value: &'static str| {
        let env = move |k: &str| (k == MANAGED_ENV).then(|| value.to_string());
        managed_by("linux", &env, Some(Path::new("/opt/sc/solidcraft")), &kind, &nothing)
    };
    assert_eq!(with("ArtCraft Launcher").as_deref(), Some("ArtCraft Launcher"));
    assert_eq!(with("  Other \u{7}Manager\n").as_deref(), Some("Other Manager"), "padding and control characters are dropped");
    assert_eq!(with("   "), None, "an empty value is not a manager");
    assert_eq!(with(&"x".repeat(500).leak()[..]).map(|n| n.len()), Some(64), "a long name is cut");
    assert_eq!(managed_by("linux", &no_env, Some(Path::new("/opt/sc/solidcraft")), &kind, &nothing), None);
}

#[test]
fn the_launchers_record_marks_the_install_it_made() {
    let exe = Path::new("/home/me/Apps/SolidCraft.AppImage");
    let appimage = InstallKind::AppImage(exe.to_path_buf());
    let env = |k: &str| (k == "HOME").then(|| "/home/me".to_string());
    let seen = std::cell::RefCell::new(Vec::new());
    let read = |bytes: Vec<u8>| {
        let seen = &seen;
        move |p: &Path| {
            seen.borrow_mut().push(p.to_path_buf());
            Some(bytes.clone())
        }
    };
    // The AppImage the launcher recorded; the running executable is inside its mount.
    let run = |path: &str| managed_by("linux", &env, Some(Path::new("/tmp/.mount_SolidXYZ/usr/bin/solidcraft")), &appimage, &read(record(path)));
    assert_eq!(run("/home/me/Apps/SolidCraft.AppImage").as_deref(), Some("ArtCraft Launcher"));
    assert_eq!(seen.borrow().as_slice(), [PathBuf::from("/home/me/.local/share/artcraft-launcher/installed.json")]);
    // Another copy, a prefix that is not a folder of ours, the root and a relative path are not ours.
    assert_eq!(run("/home/me/Apps/Other.AppImage"), None);
    assert_eq!(run("/home/me/Apps/SolidCraft.AppImage.old"), None);
    assert_eq!(run("/"), None);
    assert_eq!(run("Apps/SolidCraft.AppImage"), None);
    // No record, a damaged one, one without SolidCraft, and a record file of any other shape.
    let one = |bytes: &'static [u8]| managed_by("linux", &env, Some(exe), &appimage, &|_: &Path| Some(bytes.to_vec()));
    assert_eq!(one(b"{not json"), None);
    assert_eq!(one(br#"{"apps": {"photocraft": {"path": "/home/me/Apps/SolidCraft.AppImage"}}}"#), None);
    assert_eq!(one(br#"{"apps": {"solidcraft": {"path": 7}}}"#), None);
    assert_eq!(one(b"[]"), None);
    assert_eq!(managed_by("linux", &env, Some(exe), &appimage, &|_: &Path| None), None);
    // XDG_DATA_HOME moves the record.
    let xdg = |k: &str| (k == "XDG_DATA_HOME").then(|| "/data".to_string());
    let paths = std::cell::RefCell::new(Vec::new());
    managed_by("linux", &xdg, Some(exe), &appimage, &|p: &Path| {
        paths.borrow_mut().push(p.to_path_buf());
        None
    });
    assert_eq!(paths.into_inner(), [PathBuf::from("/data/artcraft-launcher/installed.json")]);
}

#[test]
fn the_record_matches_folders_bundles_and_windows_paths() {
    let nothing_else = |bytes: Vec<u8>| move |_: &Path| Some(bytes.clone());
    // An unpacked tarball: the record names the folder, and the launcher's own HOME is no help,
    // so the record is found beside the `apps` folder the app runs from.
    let exe = Path::new("/home/me/.local/share/artcraft-launcher/apps/solidcraft/bin/solidcraft");
    let read = |p: &Path| {
        (p == Path::new("/home/me/.local/share/artcraft-launcher/installed.json"))
            .then(|| record("/home/me/.local/share/artcraft-launcher/apps/solidcraft"))
    };
    let home = |k: &str| (k == "HOME").then(|| "/home/me/.local/share/artcraft-launcher/apps/solidcraft/home".to_string());
    assert_eq!(managed_by("linux", &home, Some(exe), &InstallKind::LinuxTarball, &read).as_deref(), Some("ArtCraft Launcher"));
    // macOS: the bundle.
    let bundle = PathBuf::from("/Applications/SolidCraft.app");
    let mac = InstallKind::MacApp(bundle.clone());
    let exe = Path::new("/Applications/SolidCraft.app/Contents/MacOS/solidcraft");
    let home = |k: &str| (k == "HOME").then(|| "/Users/me".to_string());
    let read = |p: &Path| {
        assert_eq!(p, Path::new("/Users/me/Library/Application Support/ArtCraft Launcher/installed.json"));
        Some(record("/Applications/SolidCraft.app"))
    };
    assert_eq!(managed_by("macos", &home, Some(exe), &mac, &read).as_deref(), Some("ArtCraft Launcher"));
    // Windows: case and the verbatim prefix don't matter, and the record is under LOCALAPPDATA.
    let local = |k: &str| (k == "LOCALAPPDATA").then(|| r"C:\Users\me\AppData\Local".to_string());
    let exe = Path::new(r"C:\Users\me\AppData\Local\Programs\SolidCraft\solidcraft.exe");
    let read = nothing_else(record(r"\\?\c:\users\me\appdata\local\programs\solidcraft\SOLIDCRAFT.EXE"));
    assert_eq!(managed_by("windows", &local, Some(exe), &InstallKind::WindowsExe, &read).as_deref(), Some("ArtCraft Launcher"));
    let read = nothing_else(record(r"C:\Users\me\AppData\Local\Programs\SolidCraft2"));
    assert_eq!(managed_by("windows", &local, Some(exe), &InstallKind::WindowsExe, &read), None, "a folder whose name only starts the same");
    // Linux paths are case-sensitive.
    let read = nothing_else(record("/OPT/SC"));
    assert_eq!(managed_by("linux", &no_env, Some(Path::new("/opt/sc/solidcraft")), &InstallKind::LinuxTarball, &read), None);
}

/// A harness with a newer release found and the Update window open, on an AppImage that a
/// launcher may manage. The host can download, so the one-click update is on offer unless managed.
fn open_update_window(managed: Option<&str>) -> (crate::scenario::Harness, Scratch) {
    let dir = scratch();
    let (feed, _) = next_release_feed(&dir.0);
    let mut h = crate::scenario::Harness::new();
    let get: HttpGet = Arc::new(|_| Err(FetchError::Failed("offline".into())));
    let download: install::HttpDownload = Arc::new(|_, _, _| Err(FetchError::Failed("offline".into())));
    h.app.services.http_get = Some(get);
    h.app.services.http_download = Some(download);
    h.app.updater.kind = Some(InstallKind::AppImage("/home/me/SolidCraft.AppImage".into()));
    h.app.updater.managed = Some(managed.map(str::to_string));
    h.app.updater.feed = Some(feed);
    h.frame();
    wait_for_check(&mut h);
    h.frames(2);
    h.app.updater.open = true;
    h.frames(3);
    (h, dir)
}

#[test]
fn a_managed_install_points_to_its_manager_instead_of_updating_itself() {
    let (mut h, _dir) = open_update_window(Some("ArtCraft Launcher"));
    assert_eq!(install_method(&mut h.app), None, "no AppImage self-replace");
    assert!(h.widget("Update available: update SolidCraft in ArtCraft Launcher").is_some());
    for gone in ["Update now", "Download in web browser", "Open release page"] {
        assert!(h.widget(gone).is_none(), "{gone} is not offered");
    }
    assert!(h.widget("Skip this version").is_some() && h.widget("Remind me later").is_some());
    // It still checked and still shows the pill.
    assert!(h.app.updater.release.is_some() && offered(&h.app).is_some());
    assert!(crate::scenario::rect_of("titlebar:update").is_some());
}

#[test]
fn an_unmanaged_install_updates_itself_as_before() {
    let (mut h, _dir) = open_update_window(None);
    assert_eq!(install_method(&mut h.app), Some(install::Method::AppImage("/home/me/SolidCraft.AppImage".into())));
    assert!(h.widget("Update now").is_some());
    // Next to the one-click update, the other button only opens the file's link in the web browser,
    // and its label says so (#22585).
    assert!(h.widget("Download in web browser").is_some());
    assert!(h.widget("Update available: update SolidCraft in ArtCraft Launcher").is_none());
}

#[test]
fn periodic_checks_refresh_the_offered_label() {
    let dir = scratch();
    let (feed, first) = next_release_feed(&dir.0);
    let mut h = crate::scenario::Harness::new();
    h.app.updater.feed = Some(feed.clone());
    h.frame();
    wait_for_check(&mut h);
    h.frames(2);
    assert!(h.widget(&format!("Update to {first}")).is_some());
    h.app.updater.installed = Some(Ok(install::Outcome::Restart(dir.0.join("SolidCraft.AppImage"))));
    let v = parse_version(&first).unwrap();
    let next = format!("{}.{}.0", v.major, v.minor + 1);
    std::fs::write(feed, json!({"tag_name": format!("v{next}")}).to_string()).unwrap();
    h.app.preferences.update.next_check = 0.0;
    h.frame();
    wait_for_check(&mut h);
    h.frames(2);
    assert!(h.widget(&format!("Update to {next}")).is_some());
    assert!(h.widget(&format!("Update to {first}")).is_none());
}

#[test]
fn install_selection_refreshes_the_button_and_progress_before_completion() {
    let dir = scratch();
    let target = dir.0.join("SolidCraft.AppImage");
    let name = asset_name(&InstallKind::AppImage(target.clone()), std::env::consts::ARCH, "999.1.0").unwrap();
    let mut h = crate::scenario::Harness::new();
    h.app.preferences.check_updates = false;
    let mut shown = release();
    shown.tag = "v999.0.0".into();
    h.app.updater.release = Some(shown);
    h.app.updater.kind = Some(InstallKind::AppImage(target));
    h.app.updater.open = true;
    h.app.services.http_get = Some(Arc::new(move |url| {
        if url == LATEST_API {
            return Ok(json!({"tag_name":"v999.1.0", "assets":[
                {"name": name, "browser_download_url":format!("https://github.com/tangency-labs/solidcraft/releases/download/v999.1.0/{name}")},
                {"name": install::SUMS, "browser_download_url":"https://github.com/tangency-labs/solidcraft/releases/download/v999.1.0/SHA256SUMS.txt"}
            ]}).to_string().into_bytes());
        }
        Ok(format!("{}  {name}\n", "a".repeat(64)).into_bytes())
    }));
    let (tx, rx) = std::sync::mpsc::channel();
    let rx = std::sync::Mutex::new(rx);
    h.app.services.http_download = Some(Arc::new(move |_, _, _| {
        rx.lock().unwrap().recv().unwrap();
        Err(FetchError::Failed("download stopped".into()))
    }));
    start_install(&mut h.app, &egui::Context::default());
    for _ in 0..500 {
        poll_install(&mut h.app);
        if h.app.updater.release.as_ref().unwrap().version() == "999.1.0" {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    h.frames(2);
    assert!(h.widget("Update to 999.1.0").is_some());
    assert!(h.widget("Updating to 999.1.0.").is_some());
    assert!(h.app.updater.installed.is_none());
    tx.send(()).unwrap();
}

#[test]
fn cancel_download_leaves_downloading_immediately() {
    // Cancel must clear the job from the UI at once so the card leaves "Downloading" without
    // waiting for a stalled feed or checksum GET (#8908).
    let dir = scratch();
    let target = dir.0.join("SolidCraft.AppImage");
    let name = asset_name(&InstallKind::AppImage(target.clone()), std::env::consts::ARCH, "999.1.0").unwrap();
    let mut h = crate::scenario::Harness::new();
    h.app.preferences.check_updates = false;
    let mut shown = release();
    shown.tag = "v999.0.0".into();
    h.app.updater.release = Some(shown);
    h.app.updater.kind = Some(InstallKind::AppImage(target));
    h.app.updater.open = true;
    let (gate_tx, gate_rx) = std::sync::mpsc::channel();
    let gate_rx = std::sync::Mutex::new(gate_rx);
    h.app.services.http_get = Some(Arc::new(move |url| {
        if url == LATEST_API {
            return Ok(json!({"tag_name":"v999.1.0", "assets":[
                {"name": name, "browser_download_url":format!("https://github.com/tangency-labs/solidcraft/releases/download/v999.1.0/{name}")},
                {"name": install::SUMS, "browser_download_url":"https://github.com/tangency-labs/solidcraft/releases/download/v999.1.0/SHA256SUMS.txt"}
            ]}).to_string().into_bytes());
        }
        // Stall checksum GET until the test ends so Cancel has to work before the body download.
        let _ = gate_rx.lock().unwrap().recv();
        Ok(format!("{}  {name}\n", "a".repeat(64)).into_bytes())
    }));
    h.app.services.http_download = Some(Arc::new(|_, _, _| Err(FetchError::Failed("download must not start".into()))));
    start_install(&mut h.app, &egui::Context::default());
    assert!(h.app.updater.job.is_some());
    h.frames(2);
    let cancel = h.widget("Cancel").expect("Cancel while Downloading");
    h.call("ui.click", json!({"x": cancel[0], "y": cancel[1]}));
    assert!(h.app.updater.job.is_none(), "Cancel clears the job immediately");
    assert!(h.app.updater.installed.is_none());
    assert!(h.app.updater.open, "Cancel leaves the Update window open on Offer");
    h.frames(2);
    assert!(
        h.widget("Remind me later").is_some() || h.widget("Skip this version").is_some() || h.widget("Update now").is_some(),
        "Offer returns after Cancel"
    );
    assert!(h.widget("Updating to 999.1.0.").is_none());
    let _ = gate_tx.send(());
}

#[test]
fn graphics_restart_asks_to_save_and_cancel_preserves_the_design() {
    let mut h = crate::scenario::Harness::new();
    h.app.updater.started = true;
    h.app.preferences.save_prompt_one_at_a_time = true;
    let program = std::env::current_exe().unwrap();
    h.app.services.graphics_restart = Some((program, Vec::new()));
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
    restart_graphics(&mut h.app);
    assert!(!h.app.quit_requested);
    assert!(h.app.docs.quitting.is_some());
    assert!(h.app.session.is_dirty());
    crate::documents::control(&mut h.app, &json!({"answer":"cancel"}));
    tick(&mut h.app, &h.ctx);
    assert!(!h.app.quit_requested && h.app.docs.quitting.is_none());
    assert!(h.app.session.is_dirty());
    assert!(!take_graphics_restart(&mut h.app));
    assert!(take_launch(&mut h.app).is_none());
}

#[test]
fn graphics_restart_uses_normal_quit_and_keeps_the_saved_tab_paths() {
    let mut h = crate::scenario::Harness::new();
    let program = std::env::current_exe().unwrap();
    h.app.services.graphics_restart = Some((program.clone(), Vec::new()));
    h.app.session.path = Some("/saved/design.sc".into());
    h.app.session.mark_saved();
    restart_graphics(&mut h.app);
    assert!(h.app.quit_requested);
    assert_eq!(h.app.preferences.open_designs, ["/saved/design.sc"]);
    assert!(take_graphics_restart(&mut h.app));
    assert_eq!(take_launch(&mut h.app), Some((program, Vec::new())));
    assert!(!take_graphics_restart(&mut h.app));
}

/// A verified macOS disk image never opens while the old app is still running. Quit and
/// update goes through the normal Save / Discard / Cancel flow; after cancelling, the same
/// verified image can be used again without downloading it (#18844).
#[test]
fn verified_macos_update_waits_for_quit_and_retries_after_cancel() {
    let mut h = crate::scenario::Harness::new();
    h.app.preferences.check_updates = false;
    h.app.preferences.save_prompt_one_at_a_time = true;
    h.app.updater.started = true;
    h.app.updater.kind = Some(InstallKind::MacApp("/Applications/SolidCraft.app".into()));
    h.app.updater.managed = Some(None);
    h.app.updater.release = Some(release());
    h.app.updater.open = true;
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
    assert!(h.app.session.is_dirty());

    let staging = scratch();
    let dmg = staging.0.join("SolidCraft update '0.45'.dmg");
    std::fs::write(&dmg, b"test image already verified by the download job").unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    h.app.updater.job = Some((rx, Arc::new(install::Progress::default())));
    tx.send(Ok(install::Outcome::DmgReady(dmg.clone()))).unwrap();
    poll_install(&mut h.app);
    assert_eq!(h.app.updater.installed, Some(Ok(install::Outcome::DmgReady(dmg.clone()))));
    assert!(h.app.updater.launch.is_none() && !h.app.quit_requested, "downloading and verifying must not open Finder or quit");
    h.frames(3);
    assert!(h.widget("Quit and update").is_some(), "a separate, deliberate quit action is offered");
    assert!(h.widget("1. Choose Quit and update, then save any unsaved designs when prompted.").is_some());
    assert!(h.widget("2. In Finder, drag SolidCraft to Applications, replacing the previous version.").is_some());

    let button = h.widget("Quit and update").unwrap();
    h.call("ui.click", json!({"x":button[0],"y":button[1]}));
    assert!(!h.app.quit_requested);
    assert!(h.app.docs.quitting.is_some(), "dirty designs must get a save prompt");
    let helper = install::open_dmg_after_exit(&dmg, std::process::id());
    assert_eq!(h.app.updater.launch, Some(helper.clone()));
    assert!(!take_graphics_restart(&mut h.app), "opening the DMG must not restart the app");

    crate::documents::control(&mut h.app, &json!({"answer":"cancel"}));
    tick(&mut h.app, &h.ctx);
    assert!(h.app.docs.quitting.is_none() && !h.app.quit_requested);
    assert!(take_launch(&mut h.app).is_none(), "Cancel must suppress Finder launch");
    assert!(h.app.session.is_dirty(), "Cancel must preserve edits");
    assert_eq!(h.app.updater.installed, Some(Ok(install::Outcome::DmgReady(dmg.clone()))), "the verified image remains ready");
    h.frames(2);
    assert!(h.widget("Quit and update").is_some(), "the user can retry without a download");

    h.app.session.mark_saved();
    quit_and_open_dmg(&mut h.app);
    assert!(h.app.quit_requested, "a clean design can quit normally");
    assert_eq!(take_launch(&mut h.app), Some(helper));
    assert!(take_launch(&mut h.app).is_none(), "the DMG is only opened once");
}

/// A later release check must not replace the version/notes shown beside a prepared
/// DMG, even when a newer release is found (#18844).
#[test]
fn prepared_dmg_keeps_release_details_during_subsequent_checks() {
    let mut h = crate::scenario::Harness::new();
    h.app.preferences.check_updates = false;
    let mut prepared = release();
    prepared.notes = "The prepared disk image".into();
    let tag = prepared.tag.clone();
    let notes = prepared.notes.clone();
    h.app.updater.release = Some(prepared);
    h.app.updater.installed = Some(Ok(install::Outcome::DmgReady(PathBuf::from("/tmp/prepared-image.dmg"))));

    let (tx, rx) = std::sync::mpsc::channel();
    h.app.updater.rx = Some((rx, false));
    let mut newer = release();
    newer.tag = "v999.0.0".into();
    newer.notes = "A different disk image".into();
    tx.send(Ok(newer)).unwrap();
    poll(&mut h.app);

    assert_eq!(h.app.updater.release.as_ref().map(|r| r.tag.as_str()), Some(tag.as_str()));
    assert_eq!(h.app.updater.release.as_ref().map(|r| r.notes.as_str()), Some(notes.as_str()));
    assert!(matches!(h.app.updater.installed, Some(Ok(install::Outcome::DmgReady(_)))));
}

/// When another app instance removes a staged DMG, neither the window nor the
/// direct Quit and update action may promise an unusable installer.
#[test]
fn missing_prepared_dmg_returns_to_offer_without_quitting() {
    let staging = scratch();
    let missing = staging.0.join("already-removed.dmg");
    let mut h = crate::scenario::Harness::new();
    h.app.preferences.check_updates = false;
    h.app.updater.started = true;
    h.app.updater.open = true;
    h.app.updater.release = Some(release());
    h.app.updater.installed = Some(Ok(install::Outcome::DmgReady(missing.clone())));
    quit_and_open_dmg(&mut h.app);
    assert!(h.app.updater.installed.is_none());
    assert!(h.app.updater.launch.is_none() && !h.app.quit_requested);

    // A separate check before drawing the Update window catches a removal
    // between a completed download and the next frame.
    h.app.updater.installed = Some(Ok(install::Outcome::DmgReady(missing)));
    h.frames(2);
    assert!(h.app.updater.installed.is_none());
    assert!(h.widget("Quit and update").is_none());
    assert!(h.app.updater.launch.is_none() && !h.app.quit_requested);
}

#[test]
fn an_installer_completing_during_graphics_restart_owns_the_pending_launch() {
    let mut h = crate::scenario::Harness::new();
    h.app.preferences.check_updates = false;
    h.app.preferences.save_prompt_one_at_a_time = true;
    let program = std::env::current_exe().unwrap();
    h.app.services.graphics_restart = Some((program.clone(), vec!["--control".into(), "7878".into()]));
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
    restart_graphics(&mut h.app);
    assert!(h.app.updater.graphics_restart && h.app.docs.quitting.is_some() && !h.app.quit_requested);

    let installer = PathBuf::from("solidcraft-installer");
    let arguments = vec!["install-package".to_string()];
    let (tx, rx) = std::sync::mpsc::channel();
    h.app.updater.job = Some((rx, Arc::new(install::Progress::default())));
    tx.send(Ok(install::Outcome::Installer(installer.clone(), arguments.clone()))).unwrap();
    poll_install(&mut h.app);
    assert!(!take_graphics_restart(&mut h.app), "the installer must not receive graphics restart options or design paths");
    #[cfg(windows)]
    let expected = install::relaunch_after(&installer, &arguments, &program);
    #[cfg(not(windows))]
    let expected = (installer, arguments);
    assert_eq!(take_launch(&mut h.app), Some(expected));
    assert!(h.app.docs.quitting.is_some() && !h.app.quit_requested, "the unsaved-design question still applies");
}

#[test]
fn graphics_restart_without_a_native_host_never_closes_the_app() {
    let mut h = crate::scenario::Harness::new();
    restart_graphics(&mut h.app);
    assert!(!h.app.quit_requested && h.app.docs.quitting.is_none());
    assert!(take_launch(&mut h.app).is_none());
    assert!(!take_graphics_restart(&mut h.app));
}

const FEED: &str = "https://updates.example.org/solidcraft/latest.json";

/// The least a feed has to say: a tag, the checksum list and one package, on the organization's server.
fn feed_json(with_sums: bool) -> Vec<u8> {
    let mut assets = vec![
        json!({"name": "solidcraft-linux-x86_64.AppImage", "browser_download_url": "https://updates.example.org/solidcraft/1.2.3/solidcraft-linux-x86_64.AppImage", "size": 3}),
    ];
    if with_sums {
        assets.push(json!({"name": "SHA256SUMS.txt", "browser_download_url": "https://updates.example.org/solidcraft/1.2.3/SHA256SUMS.txt"}));
    }
    json!({"tag_name": "v1.2.3", "prerelease": false, "draft": false, "assets": assets}).to_string().into_bytes()
}

/// A network that records what it was asked and answers `feed` at [`FEED`] and `github` at GitHub.
fn fetcher(feed: Result<Vec<u8>, FetchError>, github: Vec<u8>, asked: Arc<std::sync::Mutex<Vec<String>>>) -> HttpGet {
    Arc::new(move |url: &str| {
        asked.lock().unwrap().push(url.to_string());
        match url {
            FEED => feed.clone(),
            LATEST_API => Ok(github.clone()),
            other => Err(FetchError::Failed(format!("unexpected {other}"))),
        }
    })
}

#[test]
fn a_feed_answers_with_the_least_github_does_and_its_packages_may_live_on_its_own_server() {
    let r = Release::parse_feed(&feed_json(true)).unwrap();
    assert_eq!((r.tag.as_str(), r.version(), r.assets.len()), ("v1.2.3", "1.2.3", 2));
    assert!(r.assets.iter().all(|a| a.url.starts_with("https://updates.example.org/")));
    assert_eq!(r.page, RELEASES_PAGE, "no page given: the releases page");
    // GitHub's own parser still takes only GitHub's links.
    assert!(Release::parse(&feed_json(true)).unwrap().assets.is_empty());
    // Not https, or not a release: refused.
    let http =
        json!({"tag_name": "v1.2.3", "assets": [{"name": "SHA256SUMS.txt", "browser_download_url": "http://updates.example.org/SHA256SUMS.txt"}]});
    assert!(Release::parse_feed(http.to_string().as_bytes()).is_err(), "an http asset is dropped, leaving no checksum list");
    assert!(Release::parse_feed(json!({"tag_name": "v1.2.3", "prerelease": true}).to_string().as_bytes()).is_err());
    assert!(Release::parse_feed(json!({"tag_name": "v1.2.3", "draft": true}).to_string().as_bytes()).is_err());
    assert!(Release::parse_feed(b"<html>").is_err());
}

#[test]
fn a_feed_without_the_checksum_list_or_any_assets_is_a_failed_feed() {
    assert!(Release::parse_feed(&feed_json(false)).is_err());
    assert!(Release::parse_feed(br#"{"tag_name":"v1.2.3"}"#).is_err());
    assert!(Release::parse_feed(br#"{"tag_name":"v1.2.3","assets":[]}"#).is_err());
}

#[test]
fn a_feed_may_spell_https_in_any_case() {
    let upper = String::from_utf8(feed_json(true)).unwrap().replace("https://", "HTTPS://");
    let r = Release::parse_feed(upper.as_bytes()).unwrap();
    assert!(r.from_feed && r.assets.iter().all(|a| a.url.starts_with("HTTPS://")), "{r:?}");
    let github = br#"{"tag_name":"v1.2.3","assets":[{"name":"a","browser_download_url":"HTTPS://example.org/a"}]}"#;
    assert!(Release::parse(github).unwrap().assets.is_empty(), "GitHub's allowlist is unchanged");
}

#[test]
fn the_check_asks_the_feed_and_never_github_while_the_feed_works() {
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    let get = fetcher(Ok(feed_json(true)), br#"{"tag_name":"v9.9.9","assets":[]}"#.to_vec(), asked.clone());
    let r = fetch_latest(None, Some(&get), Some(FEED)).unwrap();
    assert_eq!(r.tag, "v1.2.3");
    assert_eq!(*asked.lock().unwrap(), [FEED]);
}

#[test]
fn without_a_feed_the_check_asks_github_exactly_as_before() {
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    let get = fetcher(Ok(feed_json(true)), br#"{"tag_name":"v9.9.9","assets":[]}"#.to_vec(), asked.clone());
    assert_eq!(fetch_latest(None, Some(&get), None).unwrap().tag, "v9.9.9");
    assert_eq!(*asked.lock().unwrap(), [LATEST_API]);
}

#[test]
fn a_failed_feed_fails_the_check_and_github_is_never_asked() {
    for (case, feed) in [
        ("network error", Err(FetchError::Failed("no route".into()))),
        ("not 200", Err(FetchError::Failed("HTTP 503".into()))),
        ("rate limited", Err(FetchError::RateLimited { retry_after_s: 60 })),
        ("unparsable", Ok(b"<html>not json</html>".to_vec())),
        ("not a version", Ok(br#"{"tag_name":"latest","assets":[]}"#.to_vec())),
        ("no assets", Ok(br#"{"tag_name":"v1.2.3"}"#.to_vec())),
        ("no checksum list", Ok(feed_json(false))),
    ] {
        let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
        let get = fetcher(feed, br#"{"tag_name":"v9.9.9","assets":[]}"#.to_vec(), asked.clone());
        assert!(fetch_latest(None, Some(&get), Some(FEED)).is_err(), "{case}: the feed's failure is reported");
        assert_eq!(*asked.lock().unwrap(), [FEED], "{case}: GitHub is never asked");
    }
}

#[test]
fn the_test_feed_file_wins_over_the_policy_feed() {
    let dir = scratch();
    let file = dir.0.join("feed.json");
    std::fs::write(&file, br#"{"tag_name":"v3.0.0","assets":[]}"#).unwrap();
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    let get = fetcher(Ok(feed_json(true)), Vec::new(), asked.clone());
    assert_eq!(fetch_latest(Some(&file), Some(&get), Some(FEED)).unwrap().tag, "v3.0.0");
    assert!(asked.lock().unwrap().is_empty());
}

#[test]
fn a_check_started_by_the_app_reads_the_policy_feed() {
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut h = crate::scenario::Harness::new();
    h.app.services.http_get = Some(fetcher(Ok(feed_json(true)), Vec::new(), asked.clone()));
    h.app.policy = crate::policy::Policy::from_json(&format!(r#"{{"UpdateFeedUrl": "{FEED}"}}"#));
    assert_eq!(h.app.policy.update_feed_url(), Some(FEED));
    let ctx = egui::Context::default();
    start(&mut h.app, &ctx, true);
    wait_for_check(&mut h);
    assert_eq!(*asked.lock().unwrap(), [FEED]);
    assert_eq!(h.app.updater.release.as_ref().map(|r| r.tag.as_str()), Some("v1.2.3"));
}

/// Every build but the Mac App Store one keeps the updater (`STORE_BUILD`, issue #26091).
#[test]
fn every_other_build_keeps_the_updater() {
    assert!(crate::help::listed("updates"));
    let dir = scratch();
    let (feed, version) = next_release_feed(&dir.0);
    let mut h = crate::scenario::Harness::new();
    h.app.updater.feed = Some(feed);
    assert!(available(&mut h.app));
    assert!(crate::help::available(&h.app, "updates"));
    h.frame();
    wait_for_check(&mut h);
    assert_eq!(h.app.updater.release.as_ref().map(|r| r.version().to_string()), Some(version));
    let ctx = h.ctx.clone();
    check_now(&mut h.app, &ctx);
    assert!(h.app.updater.open, "Check now shows the update window");
}

// ---- Help ▸ Versions ---------------------------------------------------------------------------

/// A release as GitHub's list gives it: an AppImage for this machine and its checksum list.
fn listed(tag: &str, prerelease: bool, notes: &str) -> Value {
    let base = format!("https://github.com/tangency-labs/solidcraft/releases/download/{tag}/");
    let image = asset_name(&InstallKind::AppImage("/x.AppImage".into()), std::env::consts::ARCH, tag).unwrap_or_default();
    let msi = asset_name(&InstallKind::WindowsMsi, std::env::consts::ARCH, tag).unwrap_or_default();
    json!({
        "tag_name": tag, "name": format!("SolidCraft {tag}"), "body": notes, "prerelease": prerelease, "draft": false,
        "published_at": "2026-12-08T22:41:01Z",
        "html_url": format!("https://github.com/tangency-labs/solidcraft/releases/tag/{tag}"),
        "assets": [
            {"name": image, "size": 7, "browser_download_url": format!("{base}{image}")},
            {"name": msi, "size": 7, "browser_download_url": format!("{base}{msi}")},
            {"name": install::SUMS, "size": 1, "browser_download_url": format!("{base}{}", install::SUMS)},
        ],
    })
}

/// Newest first: a newer release, a candidate after it, this build, and an older release.
fn release_list() -> Vec<Release> {
    let current = format!("v{}", current_version());
    let list = json!([
        listed("v999.1.0-rc.1", true, "- Candidate."),
        listed("v999.0.0", false, "## Highlights\n\n- **Faster** fillets on every edge."),
        listed(&current, false, "- This build."),
        listed("v0.59.0", false, "- The older one."),
    ]);
    Release::parse_list(list.to_string().as_bytes()).unwrap()
}

#[test]
fn the_release_list_keeps_prereleases_marked_and_drops_drafts_and_foreign_assets() {
    let mut draft = listed("v1.0.0", false, "");
    draft["draft"] = json!(true);
    let mut foreign = listed("v0.9.0", false, "");
    foreign["assets"][0]["browser_download_url"] = json!("https://evil.example/solidcraft.AppImage");
    let list = json!([listed("v2.0.0-rc.1", true, ""), draft, foreign, {"tag_name": "not a version"}]);
    let releases = Release::parse_list(list.to_string().as_bytes()).unwrap();
    assert_eq!(releases.iter().map(|r| r.tag.as_str()).collect::<Vec<_>>(), ["v2.0.0-rc.1", "v0.9.0"], "drafts and non-versions are left out");
    assert!(releases[0].prerelease && !releases[1].prerelease);
    assert_eq!(releases[1].assets.len(), 2, "an asset off the repository's release URLs is dropped, as for releases/latest");
    assert_eq!(releases[0].date(), "2026-12-08");
    assert!(Release::parse_list(b"{}").is_err(), "not a list");
    // releases/latest still refuses a pre-release.
    assert!(Release::parse(listed("v2.0.0-rc.1", true, "").to_string().as_bytes()).is_err());
    assert_eq!(versions::highlight("## Highlights\n\n- **Faster** fillets on every edge."), "Faster fillets on every edge.");
    assert!(versions::highlight(&"long words ".repeat(40)).ends_with('…'));
    // Release notes open with the same introduction and an installation list every time.
    let notes = "SolidCraft is open-source CAD.\n\n<details>\n<summary>Download</summary>\n\n- **Windows:** the msi.\n\n</details>\n\n## Highlights\n\n0.59.0 covers everything since 0.58.3.\n\n- **Sketch.** Tap a size to type it.";
    assert_eq!(versions::highlight(notes), "Sketch. Tap a size to type it.");
}

#[test]
fn the_release_list_url_is_the_one_the_host_lets_read_a_bigger_page() {
    assert!(versions::list_url(2).starts_with(versions::LIST_API) && versions::list_url(2).ends_with("&page=2"));
    #[cfg(not(target_arch = "wasm32"))]
    {
        use solidcraft_engine::plugin::github_http as http;
        assert_eq!(versions::LIST_API, http::RELEASE_LIST);
        assert_eq!(http::get_limit(&versions::list_url(1)), versions::MAX_LIST_BYTES as u64);
        assert_eq!(http::get_limit(LATEST_API), 1 << 20, "every other GET keeps its 1 MB");
    }
}

#[test]
fn the_format_table_is_ordered_and_matches_this_build() {
    let table = versions::format_table();
    assert!(table.len() > 80, "every release from 0.1.0 on");
    for pair in table.windows(2) {
        assert!(pair[0].version < pair[1].version, "{} before {}", pair[0].version, pair[1].version);
        assert!(pair[0].folded <= pair[1].folded, "{} reads less than {}", pair[1].version, pair[0].version);
    }
    // This build's own line, once the release step added it, names the format it folded.
    let this = parse_version(env!("CARGO_PKG_VERSION")).unwrap();
    let folded = solidcraft_engine::doc::format::FORMAT - u32::from(!solidcraft_engine::doc::format::pending_names().is_empty());
    if let Some(own) = table.iter().find(|e| e.version == this) {
        assert_eq!(own.folded, folded, "release_formats.txt says {this} reads {}", own.folded);
    }
    assert!(table.last().is_some_and(|e| e.version <= this && e.folded <= folded));
}

#[test]
fn a_release_reads_older_formats_and_its_own_pending_changes_only() {
    let table = versions::parse_format_table("# c\n0.9.0 10\n0.10.0 12 a-change b-change\n0.11.0 13\n");
    let entry = |v: &str| versions::format_entry(&table, v).map(|e| e.version.to_string());
    assert_eq!(entry("0.10.0").as_deref(), Some("0.10.0"));
    assert_eq!(entry("0.10.5").as_deref(), Some("0.10.0"), "a release not in the table counts as the one before it");
    assert_eq!(entry("0.11.0-rc.1").as_deref(), Some("0.10.0"), "a candidate counts as the release before it");
    assert_eq!(entry("0.8.0"), None);
    let e = versions::format_entry(&table, "0.10.0").unwrap();
    let names = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert!(versions::reads(e, 12, None));
    assert!(versions::reads(e, 13, Some(&names(&["a-change"]))), "its own pending number, with changes it has");
    assert!(!versions::reads(e, 13, Some(&names(&["a-change", "z-later"]))), "a change it never had");
    assert!(!versions::reads(e, 13, None), "the folded number a later release wrote");
    assert!(!versions::reads(versions::format_entry(&table, "0.9.0").unwrap(), 11, Some(&[])));
    let designs = vec![("/d/old.sc".to_string(), 10, None), ("/d/new.sc".to_string(), 13, None)];
    let newer = versions::newer_designs(&table, "0.9.0", &designs);
    assert_eq!(newer.iter().map(|d| (d.path.as_str(), d.format, d.reads_up_to)).collect::<Vec<_>>(), [("/d/new.sc", 13, 10)]);
    assert_eq!(versions::newer_designs(&table, "0.8.0", &designs).len(), 2, "a release older than the table reads none of them");
}

#[test]
fn a_designs_format_is_read_from_the_start_of_its_file() {
    let dir = scratch();
    let doc = solidcraft_engine::doc::Document::new("peek");
    let container = dir.0.join("new.sc");
    std::fs::write(&container, solidcraft_engine::io::write_design_container(&doc).unwrap()).unwrap();
    let (format, pending) = solidcraft_engine::io::peek_design_format_file(&container.to_string_lossy()).unwrap();
    assert_eq!(format, solidcraft_engine::doc::format::FORMAT);
    let names = solidcraft_engine::doc::format::pending_names();
    assert_eq!(pending.unwrap_or_default(), names);
    let plain = dir.0.join("old.solidcraft");
    std::fs::write(&plain, r#"{"render":{"format":"png"},"format":"solidcraft/80","name":"old","features":[]}"#).unwrap();
    assert_eq!(solidcraft_engine::io::peek_design_format_file(&plain.to_string_lossy()), Some((80, None)), "past another key's `format`");
    std::fs::write(dir.0.join("x.txt"), "not a design").unwrap();
    assert_eq!(solidcraft_engine::io::peek_design_format_file(&dir.0.join("x.txt").to_string_lossy()), None);
    assert_eq!(
        solidcraft_engine::io::design_format_in(br#"{"format" : "solidcraft/12", "format_pending": ["a"]"#),
        Some((12, Some(vec!["a".into()])))
    );
}

fn setup<'a>(kind: &'a InstallKind, method: Option<&'a install::Method>) -> versions::Setup<'a> {
    versions::Setup { kind, arch: "x86_64", current: "0.60.2", method, managed: None, organization: false, latest: Some("0.60.2") }
}

#[test]
fn each_installation_gets_its_own_way_to_switch() {
    let mut older = release();
    older.tag = "v0.59.0".into();
    let image = InstallKind::AppImage("/a/SolidCraft.AppImage".into());
    let swap = install::Method::AppImage("/a/SolidCraft.AppImage".into());
    let plan = versions::plan_for(&older, &setup(&image, Some(&swap)), Vec::new());
    assert_eq!(plan.direction, "older");
    assert!(!plan.latest);
    assert!(
        matches!(&plan.how, versions::How::Install { method: "appimage", file, removes_first: false, .. } if file == "solidcraft-linux-x86_64.AppImage")
    );
    let msi = install::Method::Msi { per_user: false };
    let plan = versions::plan_for(&older, &setup(&InstallKind::WindowsMsi, Some(&msi)), Vec::new());
    assert!(matches!(plan.how, versions::How::Install { method: "msi", removes_first: true, .. }), "an older .msi removes the newer first");
    let command = |kind: &InstallKind, r: &Release| match versions::plan_for(r, &setup(kind, None), Vec::new()).how {
        versions::How::Commands { commands, .. } => commands,
        other => panic!("{other:?}"),
    };
    assert_eq!(command(&InstallKind::Deb { repo: false }, &older), ["sudo apt install --allow-downgrades ./solidcraft-linux-x86_64.deb"]);
    assert_eq!(
        command(&InstallKind::Deb { repo: true }, &older),
        ["sudo apt install --allow-downgrades ./solidcraft-linux-x86_64.deb", "sudo apt-mark hold solidcraft"],
        "from the apt repository, an older release is held"
    );
    assert_eq!(command(&InstallKind::Rpm, &older), ["sudo dnf downgrade ./solidcraft-linux-x86_64.rpm"]);
    // The Snap Store holds only the newest release (`snap revert` would go back one revision,
    // whatever version that is): an older one is its downloaded `.snap`, the newest the store's.
    assert_eq!(command(&InstallKind::Snap { store: true }, &older), ["sudo snap install --dangerous ./solidcraft-linux-x86_64.snap"]);
    let mut newest = older.clone();
    newest.tag = "v0.60.2".into();
    assert_eq!(
        command(&InstallKind::Snap { store: true }, &newest),
        ["sudo snap refresh --unhold solidcraft", "sudo snap refresh --amend solidcraft"]
    );
    assert_eq!(command(&InstallKind::Snap { store: false }, &older), ["sudo snap install --dangerous ./solidcraft-linux-x86_64.snap"]);
    assert_eq!(
        command(&InstallKind::Flatpak(APP_ID.into()), &older),
        ["flatpak install --reinstall ./solidcraft-linux-x86_64.flatpak".to_string(), format!("flatpak mask {APP_ID}")]
    );
    let mut newest = older.clone();
    newest.tag = "v0.60.2".into();
    let mut newer_setup = setup(&InstallKind::Deb { repo: false }, None);
    newer_setup.current = "0.59.0";
    let plan = versions::plan_for(&newest, &newer_setup, vec![versions::NewerDesign { path: "x".into(), format: 1, reads_up_to: 0 }]);
    assert!(plan.latest && plan.direction == "newer" && plan.designs.is_empty(), "a newer release reads every design");
    assert!(matches!(&plan.how, versions::How::Commands { commands, .. } if commands == &["sudo apt install ./solidcraft-linux-x86_64.deb"]));
    // A tarball: the file, unpacked by hand; the browser app: its channels.
    let tarball = versions::plan_for(&release(), &setup(&InstallKind::LinuxTarball, None), Vec::new()).how;
    assert!(
        matches!(&tarball, versions::How::Commands { commands, file: Some(f), .. } if commands.is_empty() && f == "solidcraft-0.10.0-linux-x86_64.tar.gz"),
        "{tarball:?}"
    );
    assert!(matches!(versions::plan_for(&older, &setup(&InstallKind::Web, None), Vec::new()).how, versions::How::Web { .. }));
    // Who else decides.
    let mut managed = setup(&image, Some(&swap));
    managed.managed = Some("ArtCraft Launcher");
    assert!(matches!(versions::plan_for(&older, &managed, Vec::new()).how, versions::How::Managed { .. }));
    let mut org = setup(&image, Some(&swap));
    org.organization = true;
    assert_eq!(versions::plan_for(&older, &org, Vec::new()).how, versions::How::Organization);
}

#[test]
fn msi_downgrades_keep_a_way_back_and_use_it_when_the_older_version_fails() {
    let folder = Path::new(r"C:\Users\a b\AppData\Local\Programs\SolidCraft\");
    let exe = Path::new(r"C:\Users\a b\AppData\Local\Programs\SolidCraft\solidcraft.exe");
    let (program, args) = install::msi_downgrade(&install::MsiSwitch {
        target: Path::new(r"C:\Temp\solidcraft-update\v0.59.0\solidcraft-windows-x64.msi"),
        wayback: Path::new(r"C:\Temp\solidcraft-update\wayback-v0.60.2\solidcraft-windows-x64.msi"),
        target_version: "0.59.0",
        current_version: "0.60.2",
        per_user: true,
        folder,
        exe,
        result: Path::new(r"C:\Temp\solidcraft-update\switch-result.txt"),
    });
    assert_eq!(program, PathBuf::from("powershell"));
    let script = args.last().unwrap();
    assert!(script.contains(&format!("RelatedProducts('{}')", install::MSI_UPGRADE_CODE)));
    let at = |needle: &str| script.find(needle).unwrap_or_else(|| panic!("{needle} missing from {script}"));
    // Remove, install the older one, and only on failure (or a missing program) the way back.
    let (remove, target, back) =
        (at("'/x'"), at(r#"v0.59.0\solidcraft-windows-x64.msi"#), at(r#"$restore = Msi @('/i','"C:\Temp\solidcraft-update\wayback-v0.60.2"#));
    assert!(remove < target && target < back, "{script}");
    assert!(script.contains("if ($state -eq 'install_failed' -or -not (Test-Path -LiteralPath"));
    assert!(script.contains("$ok -notcontains $code"), "a failed install is told by its exit code");
    // The way back is deleted only after a switch that worked; otherwise the result is written.
    assert!(
        script.contains(
            r"if ($state -eq 'switched') { Remove-Item -LiteralPath 'C:\Temp\solidcraft-update\wayback-v0.60.2\solidcraft-windows-x64.msi'"
        )
    );
    assert!(script.contains(r"Set-Content -LiteralPath 'C:\Temp\solidcraft-update\switch-result.txt'"));
    assert!(script.contains(r#"'INSTALLFOLDER="C:\Users\a b\AppData\Local\Programs\SolidCraft"'"#), "the same folder, quoted: {script}");
    assert_eq!(script.matches("'ALLUSERS=2','MSIINSTALLPERUSER=1'").count(), 2, "both installs in the user's own context");
    assert!(script.ends_with(r"Start-Process -FilePath 'C:\Users\a b\AppData\Local\Programs\SolidCraft\solidcraft.exe'"));
}

#[test]
fn a_switch_that_was_put_back_says_so_at_the_next_start() {
    // The notice is read with no window open: install the catalogs it is worded from.
    crate::i18n::install();
    assert_eq!(install::read_switch_result("garbage"), None);
    let dir = scratch();
    let file = dir.0.join(install::SWITCH_RESULT);
    std::fs::write(&file, "target=0.59.0\r\ncurrent=0.60.2\r\nstate=install_failed\r\ncode=1603\r\nrestore=0\r\n").unwrap();
    let notice = versions::take_switch_result(&dir.0).unwrap();
    assert!(notice.contains("0.59.0") && notice.contains("1603") && notice.contains("0.60.2 was put back"), "{notice}");
    assert!(!file.exists(), "read once");
    assert_eq!(versions::take_switch_result(&dir.0), None);
    std::fs::write(&file, "target=0.59.0\ncurrent=0.60.2\nstate=install_failed\ncode=1603\nrestore=1603\n").unwrap();
    assert!(versions::take_switch_result(&dir.0).unwrap().contains("could not be put back"));
    std::fs::write(&file, "target=0.59.0\ncurrent=0.60.2\nstate=uninstall_failed\ncode=1602\nrestore=\n").unwrap();
    assert!(versions::take_switch_result(&dir.0).unwrap().contains("Nothing was changed"));
}

/// Versions on a Windows installer install whose host serves every package as `payload`.
fn msi_versions_window() -> (crate::scenario::Harness, Scratch, Arc<std::sync::Mutex<Vec<String>>>) {
    let dir = scratch();
    let mut h = crate::scenario::Harness::new();
    h.app.preferences.check_updates = false;
    h.app.updater.kind = Some(InstallKind::WindowsMsi);
    h.app.updater.managed = Some(None);
    h.app.updater.versions.feed = Some(release_list());
    let msi = asset_name(&InstallKind::WindowsMsi, std::env::consts::ARCH, "").unwrap();
    let sums = format!("{}  {msi}\n", install_hex(b"msi"));
    h.app.services.http_get = Some(Arc::new(move |_| Ok(sums.clone().into_bytes())));
    let fetched = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = fetched.clone();
    h.app.services.http_download = Some(Arc::new(move |url, to, _| {
        seen.lock().unwrap().push(url.to_string());
        std::fs::write(to, b"msi").map_err(|e| FetchError::Failed(e.to_string()))
    }));
    (h, dir, fetched)
}

fn wait_for_switch(h: &mut crate::scenario::Harness) -> Result<install::Outcome, String> {
    for _ in 0..500 {
        versions::poll(&mut h.app);
        if let Some((_, result)) = h.app.updater.versions.installed.clone() {
            return result;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    panic!("the switch didn't finish");
}

#[test]
fn going_back_on_windows_downloads_and_verifies_this_versions_installer_first() {
    let (mut h, _dir, fetched) = msi_versions_window();
    h.call("ui.help", json!({"item": "versions"}));
    h.frames(2);
    let plan = h.call("app.switch_version", json!({"version": "0.59.0"}))["result"].clone();
    assert_eq!(plan["how"]["removes_first"], true);
    let ctx = h.ctx.clone();
    versions::switch(&mut h.app, &ctx);
    let Ok(install::Outcome::Installer(program, args)) = wait_for_switch(&mut h) else { panic!("no installer") };
    assert_eq!(program, PathBuf::from("powershell"));
    let urls = fetched.lock().unwrap().clone();
    assert_eq!(urls.len(), 2, "the older package and this version's: {urls:?}");
    assert!(urls[0].contains("/v0.59.0/") && urls[1].contains(&format!("/v{}/", current_version())));
    let script = args.last().unwrap();
    assert!(script.contains("v0.59.0") && script.contains(&format!("wayback-v{}", current_version())), "{script}");
}

#[test]
fn going_back_on_windows_changes_nothing_without_a_way_back() {
    let (mut h, _dir, fetched) = msi_versions_window();
    // This version is not among the releases (a nightly, a release deleted since).
    h.app.updater.versions.feed = Some(release_list().into_iter().filter(|r| !super::same_version(r.version(), current_version())).collect());
    h.call("ui.help", json!({"item": "versions"}));
    h.frames(2);
    h.call("app.switch_version", json!({"version": "0.59.0"}));
    let ctx = h.ctx.clone();
    versions::switch(&mut h.app, &ctx);
    assert!(wait_for_switch(&mut h).unwrap_err().contains("way back"));
    assert!(fetched.lock().unwrap().is_empty(), "nothing downloaded, nothing changed");
    assert!(h.app.preferences.update.pinned.is_empty());
}

#[test]
fn a_pin_hides_the_update_while_its_version_runs() {
    let mut m = Memo { pinned: "0.59.0".into(), ..Memo::default() };
    let r = release();
    assert!(!m.offers(&r, "0.59.0", 0.0), "pinned: no offer");
    assert!(m.offers(&r, "0.9.0", 0.0), "another version than the pin is offered as before");
    m.forget_other_pin("0.59.0");
    assert_eq!(m.pinned, "0.59.0");
    m.forget_other_pin("0.60.2");
    assert!(m.pinned.is_empty(), "a start of another version ends the pin");
}

/// A pin whose switch never happened (the quit to run the installer was cancelled, or a
/// package-manager command was only copied) leaves this version running: at its next start the
/// pin goes, and so does the skip it set, so the newest release is offered again. A version the
/// user skipped themselves stays skipped.
#[test]
fn a_pin_forgets_the_skip_it_set() {
    let r = release();
    let newest = r.version().to_string();
    let mut m = Memo { pinned: "0.8.0".into(), skipped: newest.clone(), pin_skipped: newest.clone(), ..Memo::default() };
    assert!(!m.offers(&r, "0.9.0", 0.0), "skipped while the pin stands");
    m.forget_other_pin("0.9.0");
    assert!(m.pinned.is_empty() && m.skipped.is_empty() && m.pin_skipped.is_empty());
    assert!(m.offers(&r, "0.9.0", 0.0), "the newest release is offered again");
    // Skipped by the user after the pin was made: kept.
    let mut m = Memo { pinned: "0.8.0".into(), skipped: newest.clone(), pin_skipped: newest, ..Memo::default() };
    m.skip(&r);
    m.forget_other_pin("0.9.0");
    assert!(!m.offers(&r, "0.9.0", 0.0), "a version the user skipped stays skipped");
}

/// The same through Help ▸ Versions: a switch pins and skips; if this version starts again (the
/// installer's quit was cancelled), the newest release's Update shows again.
#[test]
fn a_switch_that_never_ran_offers_the_newest_again_at_the_next_start() {
    let (mut h, _dir, _target) = versions_window(b"the 0.59.0 AppImage");
    h.call("ui.help", json!({"item": "versions"}));
    h.frames(2);
    h.call("app.switch_version", json!({"version": "0.59.0"}));
    let ctx = h.ctx.clone();
    versions::switch(&mut h.app, &ctx);
    for _ in 0..500 {
        versions::poll(&mut h.app);
        if h.app.updater.versions.installed.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert_eq!(h.app.preferences.update.skipped, "999.0.0");
    let newest = h.app.updater.versions.latest().cloned().unwrap();
    assert!(!h.app.preferences.update.offers(&newest, current_version(), f64::MAX));
    // This version (not 0.59.0) starts again.
    h.app.preferences.update.forget_other_pin(current_version());
    assert!(h.app.preferences.update.offers(&newest, current_version(), f64::MAX), "the newest release is offered again");
}

/// A session confined to folders (`allow_paths`, an MCP `--allow-path`) hears only of its own
/// designs from `app.switch_version`, including one open behind another tab with unsaved changes,
/// which is named without being read; an unconfined call names it.
#[test]
fn a_confined_session_hears_only_of_its_own_designs() {
    let (mut h, dir, _target) = versions_window(b"x");
    let inside_dir = dir.0.join("agent");
    std::fs::create_dir_all(&inside_dir).unwrap();
    let inside = inside_dir.join("inside.sc");
    std::fs::write(&inside, solidcraft_engine::io::write_design_container(&solidcraft_engine::doc::Document::new("i")).unwrap()).unwrap();
    h.app.home.recent = vec![inside.to_string_lossy().to_string()];
    // A design open behind another tab: saved outside the agent's folder, with unsaved changes,
    // so it is named without being read.
    let outside = dir.0.join("outside.sc").to_string_lossy().to_string();
    let mut behind = solidcraft_engine_app::session();
    behind.execute("solid.box", &json!({"length": 1, "width": 1, "height": 1})).unwrap();
    behind.path = Some(outside.clone());
    assert!(behind.is_dirty());
    crate::documents::open_tab_behind(&mut h.app, behind).unwrap();
    h.call("ui.help", json!({"item": "versions"}));
    h.frames(2);
    let named = |reply: &Value| -> Vec<String> {
        let designs = reply["result"]["designs"].as_array().unwrap_or_else(|| panic!("no plan: {reply}"));
        designs.iter().filter_map(|d| d["path"].as_str().map(str::to_string)).collect()
    };
    let open = h.call("app.switch_version", json!({"version": "0.59.0"}));
    assert!(named(&open).contains(&outside), "unconfined, the open design is named: {open}");
    let confined = h.call("app.switch_version", json!({"version": "0.59.0", "allow_paths": [inside_dir.to_string_lossy()]}));
    assert_eq!(named(&confined), [inside.to_string_lossy().to_string()], "confined, only the design inside its folder: {confined}");
}

/// Cancel keeps the switch busy until its worker has stopped, so a second Switch can't start
/// beside it; a cancelled switch shows nothing and changes nothing.
#[test]
fn a_cancelled_switch_stays_busy_until_its_worker_stops() {
    let (mut h, _dir, target) = versions_window(b"the 0.59.0 AppImage");
    let go = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let wait = go.clone();
    let sums = format!(
        "{}  {}\n",
        install_hex(b"the 0.59.0 AppImage"),
        asset_name(&InstallKind::AppImage(target.clone()), std::env::consts::ARCH, "").unwrap()
    );
    h.app.services.http_get = Some(Arc::new(move |_| {
        while !wait.load(std::sync::atomic::Ordering::Relaxed) {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        Ok(sums.clone().into_bytes())
    }));
    h.call("ui.help", json!({"item": "versions"}));
    h.frames(2);
    h.call("app.switch_version", json!({"version": "0.59.0"}));
    let ctx = h.ctx.clone();
    versions::switch(&mut h.app, &ctx);
    assert!(h.app.updater.versions.busy());
    versions::cancel_switch(&mut h.app);
    for _ in 0..5 {
        versions::poll(&mut h.app);
    }
    assert!(h.app.updater.versions.busy(), "busy while the worker still runs");
    go.store(true, std::sync::atomic::Ordering::Relaxed);
    for _ in 0..500 {
        versions::poll(&mut h.app);
        if !h.app.updater.versions.busy() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert!(!h.app.updater.versions.busy(), "free once the worker stopped");
    assert!(h.app.updater.versions.installed.is_none(), "a cancel shows no result");
    assert_eq!(std::fs::read(&target).unwrap(), b"old");
    assert!(h.app.preferences.update.pinned.is_empty() && h.app.preferences.update.skipped.is_empty());
}

/// Versions open on an AppImage whose host downloads `payload`, with [`release_list`] as the list.
fn versions_window(payload: &'static [u8]) -> (crate::scenario::Harness, Scratch, PathBuf) {
    let dir = scratch();
    let target = dir.0.join("SolidCraft.AppImage");
    std::fs::write(&target, b"old").unwrap();
    let mut h = crate::scenario::Harness::new();
    h.app.preferences.check_updates = false;
    h.app.updater.kind = Some(InstallKind::AppImage(target.clone()));
    h.app.updater.managed = Some(None);
    h.app.updater.versions.feed = Some(release_list());
    let sums = format!("{}  {}\n", install_hex(payload), asset_name(&InstallKind::AppImage(target.clone()), std::env::consts::ARCH, "").unwrap());
    h.app.services.http_get = Some(Arc::new(move |url| {
        assert!(url.ends_with(install::SUMS), "only the checksums are asked, never the latest release: {url}");
        Ok(sums.clone().into_bytes())
    }));
    h.app.services.http_download = Some(Arc::new(move |_, to, _| std::fs::write(to, payload).map_err(|e| FetchError::Failed(e.to_string()))));
    (h, dir, target)
}

fn install_hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn versions_lists_releases_and_hides_prereleases_until_asked() {
    let (mut h, _dir, _) = versions_window(b"new");
    assert!(crate::help::listed("versions") && crate::help::available(&h.app, "versions"));
    h.call("ui.help", json!({"item": "versions"}));
    h.frames(3);
    assert!(h.app.updater.versions.open);
    let list = h.call("app.versions", json!({}))["result"].clone();
    let shown: Vec<&str> = list["releases"].as_array().unwrap().iter().map(|r| r["version"].as_str().unwrap()).collect();
    assert_eq!(shown, ["999.0.0", current_version(), "0.59.0"], "pre-releases are hidden");
    assert_eq!(list["latest"], "999.0.0");
    assert_eq!(list["releases"][0]["latest"], true);
    assert_eq!(list["releases"][1]["current"], true);
    assert_eq!(list["releases"][0]["highlight"], "Faster fillets on every edge.");
    for row in ["999.0.0", current_version(), "0.59.0"] {
        assert!(crate::scenario::rect_of(&format!("versions:row:{row}")).is_some(), "{row} is a row of the window");
    }
    let all = h.call("app.versions", json!({"prereleases": true}))["result"].clone();
    assert_eq!(all["releases"].as_array().unwrap().len(), 4);
    h.frames(2);
    assert!(crate::scenario::rect_of("versions:row:999.1.0-rc.1").is_some(), "the candidate shows");
}

#[test]
fn switching_back_warns_about_newer_designs_installs_the_pick_and_pins_it() {
    let (mut h, dir, target) = versions_window(b"the 0.59.0 AppImage");
    // A recent design saved by this build: 0.59.0 reads up to format 84.
    let design = dir.0.join("recent.sc");
    std::fs::write(&design, solidcraft_engine::io::write_design_container(&solidcraft_engine::doc::Document::new("r")).unwrap()).unwrap();
    h.app.home.recent = vec![design.to_string_lossy().to_string()];
    h.call("ui.help", json!({"item": "versions"}));
    h.frames(2);
    let plan = h.call("app.switch_version", json!({"version": "0.59.0"}))["result"].clone();
    assert_eq!(plan["direction"], "older");
    assert_eq!(plan["how"]["kind"], "install");
    assert_eq!(plan["designs"][0]["path"], design.to_string_lossy().as_ref());
    assert_eq!(plan["designs"][0]["reads_up_to"], 84);
    h.frames(3);
    assert!(h.widget("Switch to 0.59.0").is_some(), "the switch waits for the person's confirmation");
    assert!(h.widget("• recent.sc").is_some(), "the design 0.59.0 would open with a warning is named");
    assert!(h.app.updater.versions.installed.is_none() && std::fs::read(&target).unwrap() == b"old", "nothing changed before Switch");
    let ctx = h.ctx.clone();
    versions::switch(&mut h.app, &ctx);
    for _ in 0..500 {
        versions::poll(&mut h.app);
        if h.app.updater.versions.installed.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let (version, result) = h.app.updater.versions.installed.clone().unwrap();
    assert_eq!(version, "0.59.0");
    assert_eq!(result, Ok(install::Outcome::Restart(target.clone())));
    assert_eq!(std::fs::read(&target).unwrap(), b"the 0.59.0 AppImage");
    // Pinned for this feature's builds; the newest skipped for builds before it.
    assert_eq!(h.app.preferences.update.pinned, "0.59.0");
    assert_eq!(h.app.preferences.update.skipped, "999.0.0");
    h.frames(2);
    assert!(h.widget("Restart now").is_some());
    // Use latest ends both and picks the newest release.
    versions::use_latest(&mut h.app);
    assert!(h.app.preferences.update.pinned.is_empty() && h.app.preferences.update.skipped.is_empty());
    assert_eq!(h.app.updater.versions.plan.as_ref().map(|p| (p.version.as_str(), p.latest)), Some(("999.0.0", true)));
}

#[test]
fn a_package_that_does_not_verify_changes_nothing_and_pins_nothing() {
    let (mut h, _dir, target) = versions_window(b"tampered");
    // The checksum list names another file's hash.
    h.app.services.http_get =
        Some(Arc::new(|_| Ok(format!("{}  solidcraft-linux-{}.AppImage\n", "0".repeat(64), std::env::consts::ARCH).into_bytes())));
    h.call("ui.help", json!({"item": "versions"}));
    h.frames(2);
    h.call("app.switch_version", json!({"version": "0.59.0"}));
    let ctx = h.ctx.clone();
    versions::switch(&mut h.app, &ctx);
    for _ in 0..500 {
        versions::poll(&mut h.app);
        if h.app.updater.versions.installed.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let (_, result) = h.app.updater.versions.installed.clone().unwrap();
    assert!(result.unwrap_err().contains("doesn't match"));
    assert_eq!(std::fs::read(&target).unwrap(), b"old", "the installed copy is untouched");
    assert!(h.app.preferences.update.pinned.is_empty() && h.app.preferences.update.skipped.is_empty());
}

#[test]
fn switch_version_refuses_what_is_not_listed() {
    let (mut h, _dir, _) = versions_window(b"x");
    h.call("ui.help", json!({"item": "versions"}));
    h.frames(1);
    assert_eq!(h.call("app.switch_version", json!({}))["ok"], false);
    assert_eq!(h.call("app.switch_version", json!({"version": "banana"}))["ok"], false);
    assert_eq!(h.call("app.switch_version", json!({"version": "0.1.0"}))["ok"], false, "not in the list read so far");
    assert!(solidcraft_engine::control_pending::reads_only("app.versions", &json!({})));
}
