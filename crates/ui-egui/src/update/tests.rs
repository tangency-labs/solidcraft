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

/// A portable copy whose CLI is still under the name an update moved it to gets the portable
/// package again, which brings the CLI back.
#[test]
fn a_portable_copy_whose_cli_was_moved_aside_is_still_portable() {
    let get = |k: &str| (k == "ProgramFiles").then(|| "C:\\Program Files".to_string());
    let kind = |beside: &str| {
        let exists = |p: &Path| p == Path::new("/portable").join(beside);
        let exe = Some(PathBuf::from("/portable/solidcraft.exe"));
        detect(&Probe { os: "windows", release_build: true, env: &get, exe, exists: &exists, msi_dir: None, msi_user_dir: None })
    };
    assert_eq!(kind("solidcraft-cli.exe.old"), InstallKind::WindowsPortable);
    assert_eq!(kind("solidcraft.exe.old"), InstallKind::WindowsExe, "a single program keeps its own old copy there");
}

/// "Nothing was changed" is said only when it is so; else the message names what is left.
#[test]
fn a_failed_update_names_the_files_it_could_not_put_back() {
    let mut h = windows_update_offer("- Faster rebuilds.\n");
    h.app.updater.open = true;
    let mut said = |left: &[&str]| {
        let left = left.iter().map(|f| f.to_string()).collect();
        h.app.updater.installed = Some(Err(install::Stopped { why: "disk full".into(), left }));
        h.frames(3);
        let texts = h.shapes.iter().filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some(text.galley.job.text.clone()),
            _ => None,
        });
        texts.collect::<Vec<_>>().join("\n")
    };
    let whole = said(&[]);
    assert!(whole.contains("disk full") && whole.contains("Nothing was changed"), "{whole}");
    let part = said(&["solidcraft-cli.exe.old → solidcraft-cli.exe"]);
    assert!(part.contains("disk full") && part.contains("solidcraft-cli.exe.old → solidcraft-cli.exe"), "{part}");
    assert!(!part.contains("Nothing was changed"), "{part}");
}

/// A folder's name may hold the word: a cancelled update says nothing, one that left files says which.
#[test]
fn an_update_that_left_files_is_no_cancelled_one() {
    let mut h = windows_update_offer("- Faster rebuilds.\n");
    let mut kept = |why: &str, left: &[&str]| {
        let (tx, rx) = std::sync::mpsc::channel();
        h.app.updater.job = Some((rx, Arc::new(install::Progress::default())));
        tx.send(Err(install::Stopped { why: why.into(), left: left.iter().map(|f| f.to_string()).collect() })).unwrap();
        h.frames(2);
        h.app.updater.installed.take().is_some()
    };
    assert!(!kept("cancelled", &[]));
    assert!(kept("putting the new C:\\cancelled\\solidcraft-cli.exe in place: in use", &["solidcraft-cli.exe.old → solidcraft-cli.exe"]));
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
            ("failed", true, Some(Err("offline".into())), Status::Idle),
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
    let (mut h, dir) = open_update_window(None, InstallKind::AppImage("/home/me/SolidCraft.AppImage".into()));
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
fn open_update_window(managed: Option<&str>, kind: InstallKind) -> (crate::scenario::Harness, Scratch) {
    let dir = scratch();
    let (feed, _) = next_release_feed(&dir.0);
    let mut h = crate::scenario::Harness::new();
    let get: HttpGet = Arc::new(|_| Err(FetchError::Failed("offline".into())));
    let download: install::HttpDownload = Arc::new(|_, _, _| Err(FetchError::Failed("offline".into())));
    h.app.services.http_get = Some(get);
    h.app.services.http_download = Some(download);
    h.app.updater.kind = Some(kind);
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
    // Only the copies the launcher unpacks or installs in another way are its business.
    let (mut h, _dir) = open_update_window(Some("ArtCraft Launcher"), InstallKind::LinuxTarball);
    assert_eq!(install_method(&mut h.app), None, "no self-replace");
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
fn a_launcher_managed_appimage_updates_itself_and_the_launchers_record_follows() {
    let (mut h, _dir) = open_update_window(Some("ArtCraft Launcher"), InstallKind::AppImage("/home/me/SolidCraft.AppImage".into()));
    assert_eq!(install_method(&mut h.app), Some(install::Method::AppImage("/home/me/SolidCraft.AppImage".into())));
    assert!(h.widget("Update now").is_some());
    assert!(h.widget("Update available: update SolidCraft in ArtCraft Launcher").is_none());
}

#[test]
fn the_launchers_record_follows_an_appimage_update_and_nothing_else() {
    use super::launcher_record::after_update;
    let old = "/home/me/Apps/solidcraft-0.76.0-linux-x86_64.AppImage";
    let new = "/home/me/Apps/solidcraft-0.77.0-linux-x86_64.AppImage";
    let before = json!({
        "apps": {
            "pdfcraft": {"version": "0.23.2", "kind": "AppImage", "path": "/home/me/Apps/pdfcraft.AppImage", "installed_at": 2, "files": [], "needs_root": false},
            "solidcraft": {
                "version": "0.76.0", "kind": "AppImage", "path": old, "installed_at": 1,
                "files": ["/home/me/.local/share/applications/io.tangencylabs.solidcraft.desktop"], "needs_root": false
            }
        }
    });
    let after = after_update(before.to_string().as_bytes(), old, new, "0.77.0").expect("the record names this AppImage");
    assert_eq!(after["apps"]["solidcraft"]["path"], new);
    assert_eq!(after["apps"]["solidcraft"]["version"], "0.77.0");
    assert_eq!(after["apps"]["solidcraft"]["installed_at"], 1);
    assert_eq!(after["apps"]["solidcraft"]["files"], before["apps"]["solidcraft"]["files"]);
    assert_eq!(after["apps"]["pdfcraft"], before["apps"]["pdfcraft"]);
    // Another copy, a damaged record and a record of another shape are left alone.
    assert_eq!(after_update(before.to_string().as_bytes(), "/home/me/Apps/other.AppImage", new, "0.77.0"), None);
    assert_eq!(after_update(b"{not json", old, new, "0.77.0"), None);
    assert_eq!(after_update(br#"{"apps": {"solidcraft": {"path": 7}}}"#, old, new, "0.77.0"), None);
}

#[test]
fn only_the_exec_lines_of_the_desktop_entry_name_the_new_appimage() {
    use super::launcher_record::retarget_exec;
    let old = "/home/me/Apps/solidcraft-0.76.0-linux-x86_64.AppImage";
    let new = "/home/me/Apps/solidcraft-0.77.0-linux-x86_64.AppImage";
    let entry = format!("[Desktop Entry]\nName=SolidCraft\nExec=\"{old}\" %F\nIcon=solidcraft\nComment=Run {old}\n");
    let updated = retarget_exec(&entry, old, new).expect("the Exec line names the old AppImage");
    assert_eq!(updated, format!("[Desktop Entry]\nName=SolidCraft\nExec=\"{new}\" %F\nIcon=solidcraft\nComment=Run {old}\n"));
    assert_eq!(retarget_exec("[Desktop Entry]\nExec=/usr/bin/solidcraft\n", old, new), None);
}

#[test]
fn an_unmanaged_install_updates_itself_as_before() {
    let (mut h, _dir) = open_update_window(None, InstallKind::AppImage("/home/me/SolidCraft.AppImage".into()));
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
    let expected = install::relaunch_after(&installer, &arguments, &program, &install::install_result_file(&program), std::process::id());
    #[cfg(not(windows))]
    let expected = (installer, arguments);
    assert_eq!(take_launch(&mut h.app), Some(expected));
    assert!(h.app.docs.quitting.is_some() && !h.app.quit_requested, "the unsaved-design question still applies");
}

/// Only the installer's command starts while the window still shows, once. A restart, a disk image
/// and a graphics restart wait until SolidCraft has gone.
#[test]
fn only_the_installer_starts_before_the_window_is_gone() {
    let mut h = crate::scenario::Harness::new();
    let launch = (PathBuf::from("next"), vec!["argument".to_string()]);
    let installer = || install::Outcome::Installer("msiexec".into(), Vec::new());
    for (installed, graphics_restart, early) in [
        (installer(), false, true),
        (installer(), true, false),
        (install::Outcome::Restart("solidcraft".into()), false, false),
        (install::Outcome::DmgReady("solidcraft.dmg".into()), false, false),
    ] {
        h.app.updater.launch = Some(launch.clone());
        h.app.updater.graphics_restart = graphics_restart;
        h.app.updater.installed = Some(Ok(installed.clone()));
        assert_eq!(take_installer(&mut h.app), early.then(|| launch.clone()), "{installed:?}, graphics restart {graphics_restart}");
        assert_eq!(take_launch(&mut h.app), (!early).then(|| launch.clone()), "{installed:?}, graphics restart {graphics_restart}");
    }
    h.app.updater.launch = Some(launch);
    h.app.updater.installed = None;
    assert_eq!(take_installer(&mut h.app), None, "nothing was installed");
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

// ---- release notes in the interface language (#7575) ------------------------------------------

const NOTES_BASE: &str = "https://github.com/tangency-labs/solidcraft/releases/download/v999.0.0/";

/// A release whose notes are English, with translated notes for the languages in `translated`.
fn release_with_translated_notes(translated: &[&str]) -> Release {
    let assets: Vec<Value> = translated
        .iter()
        .map(|language| {
            let name = format!("release-notes.{language}.md");
            json!({"name": name, "size": 40, "browser_download_url": format!("{NOTES_BASE}{name}")})
        })
        .collect();
    let body = json!({"tag_name": "v999.0.0", "body": "- Faster rebuilds.", "assets": assets});
    Release::parse(body.to_string().as_bytes()).unwrap()
}

/// A network that serves each `release-notes.<lang>.md` as `Notes in <lang>.` and records what it was asked.
fn notes_server(asked: Arc<std::sync::Mutex<Vec<String>>>) -> HttpGet {
    Arc::new(move |url: &str| {
        asked.lock().unwrap().push(url.to_string());
        let language = url.strip_prefix(NOTES_BASE).and_then(|n| n.strip_prefix("release-notes.")).and_then(|n| n.strip_suffix(".md"));
        match language {
            Some(language) => Ok(format!("- Notes in {language}.").into_bytes()),
            None => Err(FetchError::Failed(format!("unexpected {url}"))),
        }
    })
}

#[test]
fn translated_notes_are_looked_for_in_the_language_then_its_base_language_and_never_for_english() {
    assert_eq!(translated_notes_assets("de"), ["release-notes.de.md"]);
    assert_eq!(translated_notes_assets("pt-BR"), ["release-notes.pt-BR.md", "release-notes.pt.md"]);
    assert_eq!(translated_notes_assets("zh-TW"), ["release-notes.zh-TW.md", "release-notes.zh.md"]);
    for none in ["en", "en-GB", "", "../x", "de/../../y", "de-", "a b"] {
        assert!(translated_notes_assets(none).is_empty(), "{none:?} looks for no asset");
    }
}

#[test]
fn a_check_fetches_the_notes_in_the_interface_language_only_when_the_release_has_them() {
    for (language, translated, asked_for, notes) in [
        ("de", &["de", "fr"][..], Some("de"), Some("- Notes in de.")),
        ("pt-BR", &["pt"][..], Some("pt"), Some("- Notes in pt.")),
        ("pt-BR", &["pt", "pt-BR"][..], Some("pt-BR"), Some("- Notes in pt-BR.")),
        ("ja", &["de"][..], None, None),
        ("en", &["de", "en"][..], None, None),
    ] {
        let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut release = release_with_translated_notes(translated);
        release.fetch_translated_notes(language, &notes_server(asked.clone()));
        let expected: Vec<String> = asked_for.iter().map(|l| format!("{NOTES_BASE}release-notes.{l}.md")).collect();
        assert_eq!(*asked.lock().unwrap(), expected, "{language} with {translated:?}: one request, only for a listed asset");
        assert_eq!(release.translated_notes.as_ref().map(|t| t.notes.as_str()), notes, "{language} with {translated:?}");
        let (shown, english_only) = release.notes_in(language);
        assert_eq!(shown, notes.unwrap_or("- Faster rebuilds."), "{language}");
        assert_eq!(english_only, notes.is_none() && language != "en", "{language}: the English-only line");
    }
}

#[test]
fn notes_that_fail_to_download_or_are_empty_leave_the_english_notes() {
    for answer in [Err(FetchError::Failed("HTTP 404".into())), Ok(Vec::new()), Ok(b"  \n".to_vec()), Ok(vec![0xff, 0xfe])] {
        let mut release = release_with_translated_notes(&["de"]);
        let get: HttpGet = Arc::new(move |_| answer.clone());
        release.fetch_translated_notes("de", &get);
        assert!(release.translated_notes.is_none());
        assert_eq!(release.notes_in("de"), ("- Faster rebuilds.", true));
    }
}

#[test]
fn a_rate_limited_notes_download_keeps_the_release_and_holds_the_next_request() {
    let mut release = release_with_translated_notes(&["de"]);
    let get: HttpGet = Arc::new(|_| Err(FetchError::RateLimited { retry_after_s: 1800 }));
    release.fetch_translated_notes("de", &get);
    assert_eq!(release.notes_retry_after_s, Some(1800));
    assert_eq!(release.notes_in("de"), ("- Faster rebuilds.", true), "the English notes, said so");
    let mut memo = Memo::default();
    memo.checked_every(1000.0, &Ok(release.clone()), CHECK_INTERVAL_S);
    assert_eq!(memo.rate_limited_until, 1000.0 + 1800.0, "no request before GitHub's wait is over");
    assert_eq!(memo.next_check, 1000.0 + CHECK_INTERVAL_S);
    // A policy interval shorter than the wait still waits.
    memo.checked_every(1000.0, &Ok(release), 600.0);
    assert_eq!(memo.next_check, 1000.0 + 1800.0);
    // Without a rate limit nothing is held, as before.
    let mut memo = Memo::default();
    memo.checked_every(1000.0, &Ok(release_with_translated_notes(&[])), CHECK_INTERVAL_S);
    assert_eq!(memo.rate_limited_until, 0.0);
}

#[test]
fn translated_notes_show_only_in_the_language_they_were_fetched_for() {
    let mut release = release_with_translated_notes(&["de"]);
    release.fetch_translated_notes("de", &notes_server(Arc::default()));
    assert_eq!(release.notes_in("de"), ("- Notes in de.", false));
    assert_eq!(release.notes_in("fr"), ("- Faster rebuilds.", true), "switched to French after the check: English, said so");
    assert_eq!(release.notes_in("en"), ("- Faster rebuilds.", false));
    assert_eq!(release.notes_in("en-GB"), ("- Faster rebuilds.", false));
    // A release without notes says so (update.no_notes), not that its notes are English.
    let empty = Release::parse(br#"{"tag_name":"v999.0.0","body":"","assets":[]}"#).unwrap();
    assert_eq!(empty.notes_in("de"), ("", false));
}

#[test]
fn the_update_window_says_when_its_notes_are_only_in_english() {
    let english_only = "Die Hinweise zu diesem Release gibt es nur auf Englisch.";
    let mut h = windows_update_offer("- Faster rebuilds.");
    h.call("ui.prefs", json!({"language": "de"}));
    h.frames(3);
    assert!(h.widget(english_only).is_some(), "a German window says the notes are English");
    assert!(h.widget("Faster rebuilds.").is_some(), "and still shows them");
    h.call("ui.prefs", json!({"language": "en"}));
    h.frames(3);
    assert!(h.widget("These release notes are only available in English.").is_none(), "English needs no such line");
    assert!(h.widget("Faster rebuilds.").is_some());
}

#[test]
fn the_update_window_shows_notes_in_the_interface_language_from_the_check() {
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    let latest = json!({
        "tag_name": "v999.0.0", "body": "- Faster rebuilds.",
        "assets": [{"name": "release-notes.de.md", "size": 40, "browser_download_url": format!("{NOTES_BASE}release-notes.de.md")}],
    });
    let notes = notes_server(asked.clone());
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    // Only the check this test starts, no automatic one beside it.
    h.app.preferences.check_updates = false;
    h.app.updater.kind = Some(InstallKind::WindowsMsi);
    h.app.updater.managed = Some(None);
    h.app.services.http_get = Some(Arc::new(move |url: &str| if url == LATEST_API { Ok(latest.to_string().into_bytes()) } else { notes(url) }));
    h.call("ui.prefs", json!({"language": "de"}));
    let ctx = h.ctx.clone();
    start(&mut h.app, &ctx, true);
    wait_for_check(&mut h);
    assert_eq!(*asked.lock().unwrap(), [format!("{NOTES_BASE}release-notes.de.md")]);
    h.app.updater.open = true;
    h.frames(3);
    assert!(h.widget("Notes in de.").is_some(), "the German notes show");
    assert!(h.widget("Faster rebuilds.").is_none(), "instead of the English ones");
    assert!(h.widget("Die Hinweise zu diesem Release gibt es nur auf Englisch.").is_none());
}

#[test]
fn update_max_version_caps_offers_and_ignores_invalid_policy() {
    let mut h = crate::scenario::Harness::new();
    let current = parse_version(current_version()).unwrap();
    let cap = semver::Version::new(current.major + 1, 0, 0);
    let below = semver::Version::new(current.major, current.minor + 1, 0);
    let above = semver::Version::new(cap.major + 1, 0, 0);
    for (policy, tag, expected) in [
        (cap.to_string(), below.to_string(), true),
        (cap.to_string(), cap.to_string(), true),
        (cap.to_string(), above.to_string(), false),
        ("invalid".into(), above.to_string(), true),
        ("0.0.1".into(), "0.0.1".into(), false),
    ] {
        h.app.policy = crate::policy::Policy::from_json(&json!({"UpdateMaxVersion": policy}).to_string());
        for from_feed in [false, true] {
            let mut release = Release::parse(json!({"tag_name": tag, "assets": []}).to_string().as_bytes()).unwrap();
            release.from_feed = from_feed;
            h.app.updater.release = Some(release);
            assert_eq!(offered(&h.app).is_some(), expected, "policy={policy}, tag={tag}, feed={from_feed}");
        }
    }
}

#[test]
fn update_max_version_fetches_approved_tag_only_for_github() {
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    let calls = asked.clone();
    let get: HttpGet = Arc::new(move |url| {
        calls.lock().unwrap().push(url.to_string());
        let tag = if url == LATEST_API { "v9.0.0" } else { "v2.0.0" };
        Ok(json!({"tag_name": tag, "assets": []}).to_string().into_bytes())
    });
    let cap = semver::Version::new(2, 0, 0);
    assert_eq!(fetch_approved(None, Some(&get), None, Some(&cap)).unwrap().tag, "v2.0.0");
    assert_eq!(asked.lock().unwrap().len(), 2);
    let get = fetcher(Ok(feed_json(true)), Vec::new(), asked.clone());
    let release = fetch_approved(None, Some(&get), Some(FEED), Some(&semver::Version::new(0, 0, 1))).unwrap();
    assert!(!approved(&release, Some(&semver::Version::new(0, 0, 1))));
    assert_eq!(asked.lock().unwrap().last().unwrap(), FEED);
}

#[test]
fn update_max_version_bar_paints_approval_notice() {
    let mut h = crate::scenario::Harness::new();
    h.app.preferences.check_updates = false;
    h.app.policy = crate::policy::Policy::from_json(r#"{"UpdateMaxVersion":"2.0.0"}"#);
    let mut latest = release();
    latest.tag = "v9.0.0".into();
    h.app.updater.release = Some(latest);
    h.call("ui.resize", json!({"width": 2200, "height": 900}));
    h.frames(3);
    let notice = tr!("update.approved_up_to", version = "2.0.0");
    assert!(crate::scenario::rect_of("titlebar:update").is_some());
    assert!(h.shapes.iter().any(|shape| matches!(&shape.shape,
        egui::Shape::Text(text) if text.galley.job.text == notice)));
}

#[test]
fn update_max_version_check_keeps_status_alongside_approval() {
    let cases: [fn() -> (Status, String); 3] = [
        || (Status::Checking, tr!("update.checking").to_string()),
        || (Status::UpToDate, tr!("update.up_to_date").to_string()),
        || (Status::Failed("rate limited".into()), tr!("update.failed", error = "rate limited")),
    ];
    for case in cases {
        let mut h = crate::scenario::Harness::new();
        // The harness installs the message catalog. Resolve expectations afterwards,
        // just as the status renderer does, rather than retaining pre-install keys.
        let (status, expected) = case();
        h.app.preferences.check_updates = false;
        h.app.policy = crate::policy::Policy::from_json(r#"{"UpdateMaxVersion":"2.0.0"}"#);
        h.app.services.http_get = Some(Arc::new(|_| Err(FetchError::Failed("unused".into()))));
        let mut latest = release();
        latest.tag = "v9.0.0".into();
        h.app.updater.release = Some(latest);
        h.app.updater.feed = Some(PathBuf::from("unused-feed"));
        let failed = matches!(&status, Status::Failed(_));
        h.app.updater.status = status;
        assert_eq!(check_status_message(&mut h.app), (expected.clone(), failed));
        h.app.updater.open = true;
        h.frames(3);
        for label in [expected, tr!("update.approved_up_to", version = "2.0.0")] {
            assert!(
                h.shapes.iter().any(|shape| matches!(&shape.shape,
                egui::Shape::Text(text) if text.galley.job.text == label)),
                "missing {label}"
            );
        }
    }
}

#[test]
fn update_max_version_poll_replaces_unapproved_cached_release() {
    let mut h = crate::scenario::Harness::new();
    h.app.policy = crate::policy::Policy::from_json(r#"{"UpdateMaxVersion":"2.0.0"}"#);
    let mut latest = release();
    latest.tag = "v9.0.0".into();
    h.app.updater.release = Some(latest);
    let mut approved = release();
    approved.tag = "v2.0.0".into();
    let (tx, rx) = std::sync::mpsc::channel();
    h.app.updater.rx = Some((rx, false));
    tx.send(Ok(approved)).unwrap();
    poll(&mut h.app);
    assert_eq!(offered(&h.app).unwrap().tag, "v2.0.0");
}

// ---- other SolidCraft programs at the hand-off (#33082, #30745, #22835) -----------------------

fn process(pid: u32, parent: Option<u32>, exe: &str, args: &[&str], name: &str) -> solidcraft_io::processes::Process {
    solidcraft_io::processes::Process {
        pid,
        parent,
        exe: Some(PathBuf::from(exe)),
        args: args.iter().map(std::ffi::OsString::from).collect(),
        name: name.into(),
        started: started(pid),
    }
}

/// When the fake process `pid` started.
fn started(pid: u32) -> u64 {
    1_700_000_000 + u64::from(pid)
}

/// The reports of servers `pids` waiting for their next call (solidcraft_io::at_work).
fn idle(pids: &[u32]) -> Vec<solidcraft_io::at_work::Report> {
    pids.iter().map(|&pid| solidcraft_io::at_work::Report { pid, started: started(pid), calls: 0, holds_work: false }).collect()
}

/// The MCP servers of [`windows_machine`] all waiting for a call: the apps the launchers started
/// report it.
fn windows_idle() -> Vec<solidcraft_io::at_work::Report> {
    idle(&[22, 24, 32])
}

/// What a Windows machine with the reports' setup lists: this window (watched by its crash
/// supervisor), two MCP servers that Claude started (launcher + app each), one from Codex, another
/// window, and programs that are not ours or not from this installation.
fn windows_machine() -> Vec<solidcraft_io::processes::Process> {
    let app = r"C:\Program Files\SolidCraft\solidcraft.exe";
    let cli = r"C:\Program Files\SolidCraft\solidcraft-cli.exe";
    vec![
        process(1, None, r"C:\Windows\explorer.exe", &["explorer.exe"], "explorer.exe"),
        // This window and the supervisor that started it.
        process(10, Some(1), app, &[app], "solidcraft.exe"),
        process(11, Some(10), app, &[app], "solidcraft.exe"),
        process(12, Some(11), app, &[app, "--gpu-probe", "dx12"], "solidcraft.exe"),
        // Claude's two servers and Codex's one.
        process(20, Some(1), r"C:\Users\u\AppData\Local\AnthropicClaude\claude.exe", &["claude.exe"], "claude.exe"),
        process(21, Some(20), cli, &[cli, "mcp"], "solidcraft-cli.exe"),
        process(22, Some(21), app, &[app, "--cli", "mcp"], "solidcraft.exe"),
        process(23, Some(20), cli, &[cli, "mcp"], "solidcraft-cli.exe"),
        process(24, Some(23), app, &[app, "--cli", "mcp"], "solidcraft.exe"),
        process(30, Some(1), r"C:\Users\u\AppData\Local\codex\codex.exe", &["codex.exe"], "codex.exe"),
        process(31, Some(30), cli, &[cli, "mcp"], "solidcraft-cli.exe"),
        process(32, Some(31), app, &[app, "--cli", "mcp"], "solidcraft.exe"),
        // Another window, with its supervisor.
        process(40, Some(1), app, &[app, "--new-instance"], "solidcraft.exe"),
        process(41, Some(40), app, &[app, "--new-instance"], "solidcraft.exe"),
        // Not ours: another program with a similar name, and a SolidCraft from another folder.
        process(50, Some(1), r"C:\Program Files\SolidCraftTools\solidcraft.exe", &["x", "--cli"], "solidcraft.exe"),
        process(51, Some(1), r"D:\Portable\SolidCraft\solidcraft.exe", &["x", "--cli", "mcp"], "solidcraft.exe"),
        process(52, Some(1), r"C:\Program Files\SolidCraft\uninstall-helper.exe", &["x"], "uninstall-helper.exe"),
    ]
}

#[test]
fn the_update_finds_the_mcp_servers_ai_apps_left_running_and_other_windows_but_not_itself() {
    crate::i18n::install();
    use others::Role::*;
    let found = others::find(&windows_machine(), 11, Path::new(r"C:\Program Files\SolidCraft"), &windows_idle());
    let mut summary: Vec<_> = found.iter().map(|o| (o.pid, o.role, o.counted, o.launcher, o.started_by.as_deref())).collect();
    summary.sort_by_key(|s| s.0);
    assert_eq!(
        summary,
        vec![
            (21, Background, true, true, Some("claude")),
            (22, Background, false, false, None),
            (23, Background, true, true, Some("claude")),
            (24, Background, false, false, None),
            (31, Background, true, true, Some("codex")),
            (32, Background, false, false, None),
            (40, Window, false, false, None),
            (41, Window, true, false, None),
        ],
        "this window (11), its supervisor (10) and its graphics test (12) are never counted"
    );
    assert_eq!(others::describe(&found), "3 MCP servers (started by claude, codex), 1 SolidCraft window");
}

#[test]
fn a_macos_bundle_counts_the_cli_the_app_runs_as_an_mcp_server() {
    crate::i18n::install();
    // On macOS the launcher replaces itself with the app (`SolidCraft --cli mcp`), so Activity
    // Monitor shows it as SolidCraft (#22835).
    let app = "/Applications/SolidCraft.app/Contents/MacOS/SolidCraft";
    let list = vec![
        process(5, Some(1), app, &[app], "SolidCraft"),
        process(6, Some(5), app, &[app, "--crash-watch"], "SolidCraft"),
        process(7, Some(1), "/usr/local/bin/claude", &["claude"], "claude"),
        process(8, Some(7), app, &["/usr/local/bin/solidcraft-cli", "--cli", "mcp"], "SolidCraft"),
        process(9, Some(1), "/Applications/SolidCraft Old.app/Contents/MacOS/SolidCraft", &["x", "--cli", "mcp"], "SolidCraft"),
    ];
    let found = others::find(&list, 5, Path::new("/Applications/SolidCraft.app"), &idle(&[8]));
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!((found[0].pid, found[0].role, found[0].counted), (8, others::Role::Background, true));
    assert_eq!(others::describe(&found), "1 MCP server (started by claude)");
    assert_eq!(others::installation(&install::Method::Dmg, Path::new(app)), Some(PathBuf::from("/Applications/SolidCraft.app")));
    assert_eq!(others::installation(&install::Method::AppImage("/x.AppImage".into()), Path::new("/tmp/.mount_x/usr/bin/solidcraft")), None);
}

/// A fake system for [`others::close`]: who was asked, who was ended, who still runs.
struct FakeSystem {
    running: std::cell::RefCell<Vec<u32>>,
    log: std::cell::RefCell<Vec<String>>,
    /// Programs that end when asked; the others ignore it (an old CLI, a window that keeps a prompt).
    answers: Vec<u32>,
    /// Programs that can't be asked at all.
    unaskable: Vec<u32>,
    /// Idle servers that stop when asked to (the others have started a call or hold work since);
    /// a launcher stops with the app it started.
    stops: Vec<u32>,
}

impl FakeSystem {
    fn close(&self, others: &[others::Other], windows: bool) -> Vec<others::Other> {
        self.close_asking(others, windows, true)
    }

    fn close_asking(&self, others: &[others::Other], windows: bool, ask_windows: bool) -> Vec<others::Other> {
        let ask = |pid: u32| {
            self.log.borrow_mut().push(format!("ask {pid}"));
            if self.unaskable.contains(&pid) {
                return false;
            }
            if self.answers.contains(&pid) {
                self.running.borrow_mut().retain(|p| *p != pid);
            }
            true
        };
        let end = |pid: u32| {
            self.log.borrow_mut().push(format!("end {pid}"));
            self.running.borrow_mut().retain(|p| *p != pid);
            true
        };
        let stop = |pid: u32| {
            self.log.borrow_mut().push(format!("stop {pid}"));
            if self.stops.contains(&pid) {
                self.running.borrow_mut().retain(|p| *p != pid);
            }
            true
        };
        let running = |pid: u32| self.running.borrow().contains(&pid);
        // Waiting takes no time: the fake clock jumps past every grace period.
        let sleep = |_: std::time::Duration| {};
        let how = others::Ending { stop: &stop, ask: &ask, end: &end, running: &running, sleep: &sleep };
        others::close_asking(others, windows, ask_windows, &how)
    }
}

#[test]
fn idle_mcp_servers_are_asked_to_stop_and_a_window_is_never_ended() {
    let found = others::find(&windows_machine(), 11, Path::new(r"C:\Program Files\SolidCraft"), &windows_idle());
    let all: Vec<u32> = found.iter().map(|o| o.pid).collect();
    // Claude's servers (and their launchers) stop when asked; Codex's has started a call since
    // its report, so it refuses. The other window keeps a save prompt open.
    let fake = FakeSystem {
        running: std::cell::RefCell::new(all.clone()),
        log: Default::default(),
        answers: vec![22, 24, 31, 32],
        unaskable: vec![],
        stops: vec![21, 22, 23, 24],
    };
    let left = fake.close(&found, false);
    assert_eq!(left.iter().map(|o| o.pid).collect::<Vec<_>>(), vec![31, 32, 40, 41], "the server that refused, and the window");
    let log = fake.log.borrow().clone();
    assert!(["stop 22", "stop 24", "stop 32"].iter().all(|l| log.contains(&l.to_string())), "{log:?}");
    assert!(!log.iter().any(|l| l.starts_with("ask 3") || l.starts_with("end 3")), "a server that refused is never signalled: {log:?}");
    assert!(left.iter().filter(|o| o.role == others::Role::Background).all(|o| o.busy), "it is at work now: {left:?}");
    assert!(!log.iter().any(|l| l.ends_with(" 40") || l.ends_with(" 41")), "windows are not touched before the user says so: {log:?}");

    // Close them and update, where windows are asked (Windows: the close button's request): the
    // server at work is asked and then ended; the window is asked, never ended, and keeps its
    // prompt open.
    fake.log.borrow_mut().clear();
    let left = fake.close(&left, true);
    assert_eq!(left.iter().map(|o| o.pid).collect::<Vec<_>>(), vec![40, 41]);
    let log = fake.log.borrow().clone();
    assert!(log.contains(&"ask 32".into()) && log.contains(&"ask 41".into()), "{log:?}");
    assert!(!log.contains(&"ask 40".into()), "the window is asked, not the copy that watches it: {log:?}");
    assert!(!log.iter().any(|l| l.starts_with("end 4")), "a window is never ended: {log:?}");
}

/// On macOS and Linux a window answers SIGTERM by quitting without asking about unsaved designs
/// (system_quit.rs), so the update never signals one: with the windows included it ends the MCP
/// servers as always, sends nothing to the window, and waits for the user to close it. A window
/// closed within the wait lets the update go on; one still open is what is left.
#[test]
fn on_unix_a_window_is_never_signalled_and_the_update_waits_for_the_user_to_close_it() {
    assert_eq!(others::ASKS_WINDOWS, !cfg!(unix));
    let found = others::find(&windows_machine(), 11, Path::new(r"C:\Program Files\SolidCraft"), &windows_idle());
    let all: Vec<u32> = found.iter().map(|o| o.pid).collect();
    let fake = FakeSystem {
        running: std::cell::RefCell::new(all.clone()),
        log: Default::default(),
        answers: vec![22, 24],
        unaskable: vec![32],
        stops: Vec::new(),
    };
    let left: Vec<u32> = fake.close_asking(&found, true, false).iter().map(|o| o.pid).collect();
    assert_eq!(left, vec![40, 41], "the window stays until the user closes it");
    let log = fake.log.borrow().clone();
    assert!(!log.iter().any(|l| l.ends_with(" 40") || l.ends_with(" 41")), "a window is never signalled: {log:?}");
    assert!(log.contains(&"ask 22".into()) && log.contains(&"end 32".into()), "the MCP servers are still closed: {log:?}");

    // The user closes the window while the update waits: nothing is left, and still nothing was
    // sent to it.
    let user =
        FakeSystem { running: std::cell::RefCell::new(all), log: Default::default(), answers: vec![22, 24], unaskable: vec![32], stops: Vec::new() };
    let waited = std::cell::Cell::new(0u32);
    let ask = |pid: u32| {
        user.log.borrow_mut().push(format!("ask {pid}"));
        if user.answers.contains(&pid) {
            user.running.borrow_mut().retain(|p| *p != pid);
        }
        !user.unaskable.contains(&pid)
    };
    let end = |pid: u32| {
        user.log.borrow_mut().push(format!("end {pid}"));
        user.running.borrow_mut().retain(|p| *p != pid);
        true
    };
    let running = |pid: u32| user.running.borrow().contains(&pid);
    // Ten seconds into the wait, the user closes the window (and the copy that watches it).
    let sleep = |step: std::time::Duration| {
        waited.set(waited.get() + u32::try_from(step.as_millis()).unwrap_or(u32::MAX));
        if waited.get() >= 10_000 {
            user.running.borrow_mut().retain(|p| *p != 40 && *p != 41);
        }
    };
    let stop = |_: u32| true;
    let how = others::Ending { stop: &stop, ask: &ask, end: &end, running: &running, sleep: &sleep };
    assert!(others::close_asking(&found, true, false, &how).is_empty());
    let log = user.log.borrow().clone();
    assert!(!log.iter().any(|l| l.ends_with(" 40") || l.ends_with(" 41")), "{log:?}");
}

/// Real programs that look like SolidCraft's: copies of a sleeper named `solidcraft-cli` (a CLI,
/// as an MCP client starts it) and `solidcraft` (a window), in a folder that stands for the
/// installation. The update finds both; the CLI, which says nothing of its work, is at work: left
/// alone unasked, and asked to end with SIGTERM once the user says so. The window is left running.
#[cfg(unix)]
#[test]
fn a_command_line_run_holding_the_installation_is_ended_only_once_the_user_says_so() {
    let install = scratch();
    let build = scratch();
    // A program of our own that only sleeps, built here (whoever runs this has rustc). A copy of the
    // system's `sleep` does not run everywhere: macOS kills it at launch, and on Ubuntu 26.04 it is
    // one program for many commands, which goes by its own name and so ends at once when renamed.
    let source = build.0.join("sleeper.rs");
    std::fs::write(&source, "fn main() { let s = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(0); std::thread::sleep(std::time::Duration::from_secs(s)); }").unwrap();
    let sleep = build.0.join("sleeper");
    let out = std::process::Command::new("rustc").arg("-o").arg(&sleep).arg(&source).output().unwrap();
    assert!(out.status.success(), "rustc: {}", String::from_utf8_lossy(&out.stderr));
    for name in ["solidcraft-cli", "solidcraft"] {
        std::fs::copy(&sleep, install.0.join(name)).unwrap();
    }
    struct Kill(std::process::Child);
    impl Drop for Kill {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let mut server = Kill(std::process::Command::new(install.0.join("solidcraft-cli")).arg("600").spawn().unwrap());
    let window = Kill(std::process::Command::new(install.0.join("solidcraft")).arg("601").spawn().unwrap());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let found = loop {
        // The server says nothing (no report): it is at work.
        let found = others::find(&solidcraft_io::processes::list(), std::process::id(), &install.0, &[]);
        if found.len() >= 2 || std::time::Instant::now() > deadline {
            break found;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    let role = |pid: u32| found.iter().find(|o| o.pid == pid).map(|o| o.role);
    assert_eq!(role(server.0.id()), Some(others::Role::Background), "{found:?}");
    assert_eq!(role(window.0.id()), Some(others::Role::Window), "{found:?}");
    assert!(found.iter().any(|o| o.pid == server.0.id() && o.busy));
    // Unasked, a program at work is left alone.
    let left = others::close(&found, false, &others::system());
    assert!(left.iter().any(|o| o.pid == server.0.id()) && left.iter().any(|o| o.pid == window.0.id()), "{left:?}");
    // The user said to end it (the window aside, which the user closes on Unix).
    let servers: Vec<_> = found.iter().filter(|o| o.role == others::Role::Background).cloned().collect();
    assert!(others::close(&servers, true, &others::system()).is_empty());
    let status = server.0.wait().unwrap();
    use std::os::unix::process::ExitStatusExt as _;
    assert_eq!(status.signal(), Some(15), "asked with SIGTERM, not killed: {status:?}");
}

/// The Update window names what still runs, and Close them and update goes on with the update.
#[test]
fn a_blocked_update_names_what_runs_and_close_them_and_update_goes_on() {
    let mut h = crate::scenario::Harness::new();
    h.app.preferences.check_updates = false;
    h.app.updater.started = true;
    h.app.updater.managed = Some(None);
    h.app.updater.release = Some(release());
    h.app.updater.open = true;
    let installer = (PathBuf::from("msiexec"), vec!["/i".to_string()]);
    h.app.updater.installed = Some(Ok(install::Outcome::Installer(installer.0.clone(), installer.1.clone())));
    h.app.updater.pending = Some(installer.clone());
    h.app.updater.blocked = others::find(&windows_machine(), 11, Path::new(r"C:\Program Files\SolidCraft"), &windows_idle())
        .into_iter()
        .filter(|o| o.role == others::Role::Window)
        .collect();
    h.frames(3);
    assert!(h.app.updater.launch.is_none() && !h.app.quit_requested, "a blocked update does not quit");
    // Where windows are asked (Windows), the button asks them; on macOS and Linux the user
    // closes them, and the button waits for that.
    let (message, label) = if others::ASKS_WINDOWS {
        (
            "Still running from this installation: 1 SolidCraft window. The update can't replace SolidCraft while they run. Close them and update asks them to close; a SolidCraft window asks about unsaved designs first.",
            "Close them and update",
        )
    } else {
        (
            "Still running from this installation: 1 SolidCraft window. The update can't replace SolidCraft while they run. Close those SolidCraft windows yourself, so each can ask about its unsaved designs; Update when they're closed ends the MCP servers and waits up to a minute for the windows.",
            "Update when they're closed",
        )
    };
    assert!(h.widget(message).is_some(), "{message}");
    let button = h.widget(label).unwrap();
    h.call("ui.click", json!({"x":button[0],"y":button[1]}));
    // The test program is no installer-replaced installation (see others::installation), so the
    // hand-off goes on without waiting; a frame or two at most.
    for _ in 0..50 {
        if h.app.updater.launch.is_some() {
            break;
        }
        h.frames(1);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(h.app.updater.blocked.is_empty());
    assert_eq!(take_launch(&mut h.app), Some(installer));
    assert!(h.app.quit_requested);
}

// ---- programs at work, and quitting the last window -------------------------------------------

/// A Mac where Claude's server answers a call, Cursor's waits for one, a command-line run (which
/// reports nothing) renders, and Finder keeps both Quick Look extensions.
fn mac_machine() -> Vec<solidcraft_io::processes::Process> {
    let app = "/Applications/SolidCraft.app/Contents/MacOS/SolidCraft";
    let plugins = "/Applications/SolidCraft.app/Contents/PlugIns";
    vec![
        process(5, Some(1), app, &[app], "SolidCraft"),
        process(7, Some(1), "/Applications/Claude.app/Contents/MacOS/Claude", &["Claude"], "Claude"),
        process(8, Some(7), app, &[app, "--cli", "mcp"], "SolidCraft"),
        process(9, Some(1), "/Applications/Cursor.app/Contents/MacOS/Cursor", &["Cursor"], "Cursor"),
        process(10, Some(9), app, &[app, "--cli", "mcp"], "SolidCraft"),
        process(11, Some(1), "/bin/zsh", &["zsh"], "zsh"),
        process(12, Some(11), app, &[app, "--cli", "run", "part.json", "--out", "part.step"], "SolidCraft"),
        process(
            13,
            Some(1),
            &format!("{plugins}/SolidCraftThumbnail.appex/Contents/MacOS/solidcraft-thumbnail-extension"),
            &["solidcraft-thumbnail-extension"],
            "solidcraft-thumbnail-extension",
        ),
        process(
            14,
            Some(1),
            &format!("{plugins}/SolidCraftPreview.appex/Contents/MacOS/solidcraft-preview-extension"),
            &["solidcraft-preview-extension"],
            "solidcraft-preview-extension",
        ),
    ]
}

/// Claude's server is answering a call; Cursor's waits.
fn mac_reports() -> Vec<solidcraft_io::at_work::Report> {
    vec![
        solidcraft_io::at_work::Report { pid: 8, started: started(8), calls: 1, holds_work: false },
        solidcraft_io::at_work::Report { pid: 10, started: started(10), calls: 0, holds_work: false },
    ]
}

#[test]
fn servers_answering_calls_and_command_line_runs_are_at_work_and_quick_look_is_found() {
    crate::i18n::install();
    use others::Role::*;
    let found = others::find(&mac_machine(), 5, Path::new("/Applications/SolidCraft.app"), &mac_reports());
    let summary: Vec<_> = found.iter().map(|o| (o.pid, o.role, o.busy, o.started_by.as_deref())).collect();
    assert_eq!(
        summary,
        vec![
            (8, Background, true, Some("Claude")),
            (10, Background, false, Some("Cursor")),
            (12, Background, true, Some("zsh")),
            (13, QuickLook, false, None),
            (14, QuickLook, false, None),
        ],
        "a run reports nothing, so it is at work"
    );
    assert_eq!(
        others::describe(&found),
        "1 MCP server (started by Cursor), 2 SolidCraft programs at work (started by Claude, zsh), 2 Quick Look extensions"
    );
    // A run whose terminal closed belongs to the system now, which started nothing.
    let app = "/Applications/SolidCraft.app/Contents/MacOS/SolidCraft";
    let orphan = vec![
        process(5, Some(1), app, &[app], "SolidCraft"),
        process(1, None, "/sbin/launchd", &["launchd"], "launchd"),
        process(30, Some(1), app, &[app, "--cli", "run", "part.json"], "SolidCraft"),
    ];
    let found = others::find(&orphan, 5, Path::new("/Applications/SolidCraft.app"), &[]);
    assert_eq!(others::describe(&found), "1 SolidCraft program at work");
    // A report left by an earlier program with the same id says nothing about this one.
    let reused = vec![solidcraft_io::at_work::Report { pid: 10, started: started(10) - 60, calls: 0, holds_work: false }];
    let found = others::find(&mac_machine(), 5, Path::new("/Applications/SolidCraft.app"), &reused);
    assert!(found.iter().find(|o| o.pid == 10).is_some_and(|o| o.busy));
    // On Windows the launcher is at work when the app it started is.
    let reports = vec![solidcraft_io::at_work::Report { pid: 22, started: started(22), calls: 2, holds_work: false }];
    let found = others::find(&windows_machine(), 11, Path::new(r"C:\Program Files\SolidCraft"), &reports);
    let busy = |pid: u32| found.iter().find(|o| o.pid == pid).map(|o| o.busy);
    assert_eq!((busy(21), busy(22)), (Some(true), Some(true)));
}

#[test]
fn programs_at_work_are_ended_only_when_the_user_says_so() {
    let found = others::find(&mac_machine(), 5, Path::new("/Applications/SolidCraft.app"), &mac_reports());
    let all: Vec<u32> = found.iter().map(|o| o.pid).collect();
    let fake = FakeSystem {
        running: std::cell::RefCell::new(all.clone()),
        log: Default::default(),
        answers: all.clone(),
        unaskable: vec![],
        stops: vec![10],
    };
    let left: Vec<u32> = fake.close(&found, false).iter().map(|o| o.pid).collect();
    assert_eq!(left, vec![8, 12], "the server answering a call and the run go on");
    let log = fake.log.borrow().clone();
    assert!(!log.iter().any(|l| l.ends_with(" 8") || l.ends_with(" 12")), "nothing was sent to them: {log:?}");
    assert!(["stop 10", "ask 13", "ask 14"].iter().all(|a| log.contains(&a.to_string())), "{log:?}");
    // Close them and update.
    assert!(fake.close(&found, true).is_empty());
    let log = fake.log.borrow().clone();
    assert!(log.contains(&"ask 8".into()) && log.contains(&"ask 12".into()), "{log:?}");
}

#[test]
fn quitting_the_last_window_frees_the_installation_only_for_an_update() {
    let found = others::find(&mac_machine(), 5, Path::new("/Applications/SolidCraft.app"), &mac_reports());
    let pids = |list: &[others::Other]| list.iter().map(|o| o.pid).collect::<Vec<_>>();
    // No update known: only the Quick Look extensions, which hold nothing; the AI apps keep
    // their servers.
    let plan = others::at_quit(&found, false).unwrap();
    assert_eq!((pids(&plan.end), pids(&plan.ask)), (vec![13, 14], vec![]));
    // An update waits: the waiting server goes too, and the user is asked about the two at work.
    let plan = others::at_quit(&found, true).unwrap();
    assert_eq!((pids(&plan.end), pids(&plan.ask)), (vec![10, 13, 14], vec![8, 12]));
    // Another SolidCraft window still uses the installation: nothing is done.
    let mut with_window = mac_machine();
    let app = "/Applications/SolidCraft.app/Contents/MacOS/SolidCraft";
    with_window.push(process(20, Some(1), app, &[app], "SolidCraft"));
    let found = others::find(&with_window, 5, Path::new("/Applications/SolidCraft.app"), &mac_reports());
    assert_eq!(others::at_quit(&found, true), None);
}

#[test]
fn the_installation_quitting_frees_is_one_an_updater_replaces_in_place() {
    let mac = Path::new("/Applications/SolidCraft.app/Contents/MacOS/SolidCraft");
    assert_eq!(
        at_quit::root(&InstallKind::MacApp(PathBuf::from("/Applications/SolidCraft.app")), mac),
        Some(PathBuf::from("/Applications/SolidCraft.app"))
    );
    let win = Path::new(r"C:\Users\u\AppData\Local\ArtCraft Launcher\apps\solidcraft\solidcraft.exe");
    assert_eq!(at_quit::root(&InstallKind::WindowsExe, win), win.parent().map(Path::to_path_buf));
    assert_eq!(at_quit::root(&InstallKind::LinuxTarball, Path::new("/opt/solidcraft/solidcraft")), Some(PathBuf::from("/opt/solidcraft")));
    for kind in [InstallKind::Dev, InstallKind::Web, InstallKind::AppImage("/x.AppImage".into()), InstallKind::Deb { repo: true }, InstallKind::Rpm] {
        assert_eq!(at_quit::root(&kind, Path::new("/usr/bin/solidcraft")), None, "{kind:?}");
    }
}

/// A program at work that no system runs: ending it does nothing.
fn nobody(pid: u32) -> others::Other {
    others::Other { pid, role: others::Role::Background, counted: true, launcher: false, started_by: Some("Claude".into()), busy: true }
}

/// A quit with an update waiting finds a program at work: the window stays until the user
/// answers, Leave them running quits, and so does End them and quit.
#[test]
fn quitting_asks_about_programs_at_work_and_either_answer_quits() {
    for (button, ends) in [("Leave them running", false), ("End them and quit", true)] {
        let mut h = crate::scenario::Harness::new();
        at_quit::set_root(&mut h.app, Some(PathBuf::from("/Applications/SolidCraft.app")));
        // An update waits: a release newer than this build.
        h.app.updater.release = Some(Release { tag: "v999.0.0".into(), ..release() });
        h.app.docs.quit_chosen = true;
        h.app.quit_requested = true;
        assert!(!h.app.ready_to_quit(), "the window waits for the look");
        // What the look found (an id no system gives, so nothing real is signalled).
        let pid = u32::MAX - 7;
        at_quit::decide(&mut h.app, Some(others::AtQuit { end: Vec::new(), ask: vec![nobody(pid)] }));
        h.frames(3);
        assert!(at_quit::asking(&h.app) && !h.app.ready_to_quit());
        let text = "Still at work from this installation: 1 SolidCraft program at work (started by Claude). An update for SolidCraft is waiting, and it can't replace SolidCraft while they run. Ending them stops what they are doing; AI apps start their MCP servers again when they next need them.";
        assert!(h.widget(text).is_some(), "the question names what is at work");
        let at = h.widget(button).unwrap();
        h.call("ui.click", json!({"x": at[0], "y": at[1]}));
        h.frames(2);
        assert!(!at_quit::asking(&h.app) && h.app.ready_to_quit(), "{button} quits");
        assert_eq!(at_quit::take_ending(&mut h.app).map(|e| e.join().is_ok()), ends.then_some(true), "{button}");
    }
}

/// Nothing at work, or a quit without prompts: nothing is asked, and the window closes.
#[test]
fn a_quit_with_nothing_at_work_or_without_prompts_asks_nothing() {
    let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    at_quit::set_root(&mut app, Some(PathBuf::from("/Applications/SolidCraft.app")));
    app.docs.quit_chosen = true;
    app.quit_requested = true;
    at_quit::decide(&mut app, Some(others::AtQuit::default()));
    assert!(!at_quit::asking(&app) && at_quit::settled(&app));
    let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    at_quit::set_root(&mut app, Some(PathBuf::from("/Applications/SolidCraft.app")));
    app.docs.quit_chosen = true;
    app.quit_requested = true;
    app.updater.at_quit.unattended = true;
    at_quit::decide(&mut app, Some(others::AtQuit { end: Vec::new(), ask: vec![nobody(u32::MAX - 8)] }));
    assert!(!at_quit::asking(&app) && at_quit::settled(&app), "the program at work is left running");
    assert!(at_quit::take_ending(&mut app).is_none());
    // The system quitting while the question waits: nobody answers, so the window closes.
    let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    at_quit::set_root(&mut app, Some(PathBuf::from("/Applications/SolidCraft.app")));
    app.docs.quit_chosen = true;
    app.quit_requested = true;
    at_quit::decide(&mut app, Some(others::AtQuit { end: Vec::new(), ask: vec![nobody(u32::MAX - 9)] }));
    assert!(at_quit::asking(&app));
    at_quit::system_quit(&mut app);
    assert!(at_quit::settled(&app) && at_quit::take_ending(&mut app).is_none());
    // The system's own quit (shutdown) doesn't look at all.
    let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    at_quit::set_root(&mut app, Some(PathBuf::from("/Applications/SolidCraft.app")));
    app.quit_requested = true;
    assert!(at_quit::settled(&app));
}

/// A lost graphics device or a system stop closes the app while the question waits, or while the
/// look for it still runs: nobody can answer, and the programs at work are left running.
#[test]
fn a_forced_close_ends_a_quit_that_waits_for_an_answer() {
    for asked in [true, false] {
        let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        at_quit::set_root(&mut app, Some(PathBuf::from("/Applications/SolidCraft.app")));
        app.updater.release = Some(Release { tag: "v999.0.0".into(), ..release() });
        app.docs.quit_chosen = true;
        app.quit_requested = true;
        if asked {
            at_quit::decide(&mut app, Some(others::AtQuit { end: Vec::new(), ask: vec![nobody(u32::MAX - 12)] }));
        }
        assert_eq!(at_quit::asking(&app), asked);
        assert!(!at_quit::settled(&app), "the chosen quit waits");
        app.force_close();
        assert!(!at_quit::asking(&app) && at_quit::settled(&app), "the forced close does not");
        assert!(at_quit::take_ending(&mut app).is_none(), "nothing is ended");
    }
}

/// The question shows in a clean view too: the quit waits for its answer.
#[test]
fn the_quit_question_shows_in_a_clean_view() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("tab.window.clean", json!({"on": true})).unwrap();
    assert!(crate::view_windows::is_clean(&h.app));
    at_quit::set_root(&mut h.app, Some(PathBuf::from("/Applications/SolidCraft.app")));
    h.app.docs.quit_chosen = true;
    h.app.quit_requested = true;
    at_quit::decide(&mut h.app, Some(others::AtQuit { end: Vec::new(), ask: vec![nobody(u32::MAX - 10)] }));
    h.frames(3);
    let at = h.widget("Leave them running").expect("the question is shown in the clean view");
    h.call("ui.click", json!({"x": at[0], "y": at[1]}));
    h.frames(2);
    assert!(h.app.ready_to_quit());
}

/// `app.quit {ask: false}`: refused for an unsaved design, it leaves the next quit's question as
/// it was; accepted while the question is open, it answers Leave them running.
#[test]
fn a_quit_without_prompts_leaves_programs_at_work_only_when_it_goes_ahead() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("parameters.add", json!({"name": "width", "expression": "12 mm"})).unwrap();
    let refused = h.call("app.quit", json!({"ask": false}));
    assert_eq!(refused["ok"], false, "{refused}");
    assert!(!h.app.updater.at_quit.unattended, "a refused quit changes nothing");

    let mut h = crate::scenario::Harness::new();
    at_quit::set_root(&mut h.app, Some(PathBuf::from("/Applications/SolidCraft.app")));
    h.app.docs.quit_chosen = true;
    h.app.quit_requested = true;
    at_quit::decide(&mut h.app, Some(others::AtQuit { end: Vec::new(), ask: vec![nobody(u32::MAX - 11)] }));
    h.frames(2);
    assert!(at_quit::asking(&h.app));
    assert_eq!(h.call("app.quit", json!({"ask": false, "force": true}))["result"]["quitting"], true);
    h.frames(2);
    assert!(!at_quit::asking(&h.app) && h.app.ready_to_quit(), "nobody answers: the programs are left running");
    assert!(at_quit::take_ending(&mut h.app).is_none());
}

/// End them and quit ends what the question named, and nothing else with consent: a server
/// that read as idle is only asked to stop, and one that has started a call since (while the
/// question was open, or whose report could not be brought up to date) refuses and is never
/// signalled.
#[test]
fn end_them_and_quit_signals_only_what_the_question_named() {
    let found = others::find(&mac_machine(), 5, Path::new("/Applications/SolidCraft.app"), &mac_reports());
    let plan = others::at_quit(&found, true).unwrap();
    let pids = |list: &[others::Other]| list.iter().map(|o| o.pid).collect::<Vec<_>>();
    let ending = at_quit::ending(plan.clone(), at_quit::Answer::End);
    assert_eq!((pids(&ending.guarded), pids(&ending.consented)), (vec![10, 13, 14], vec![8, 12]));
    let leaving = at_quit::ending(plan, at_quit::Answer::Leave);
    assert_eq!((pids(&leaving.guarded), pids(&leaving.consented)), (vec![10, 13, 14], vec![]));
    // Server 10 read as idle but is answering a call now: it refuses to stop.
    let all: Vec<u32> = found.iter().map(|o| o.pid).collect();
    let fake = FakeSystem { running: std::cell::RefCell::new(all.clone()), log: Default::default(), answers: all, unaskable: vec![], stops: vec![] };
    let left = fake.close(&ending.guarded, false);
    assert_eq!(pids(&left), vec![10], "{left:?}");
    assert!(left[0].busy, "it is at work now");
    let consented = fake.close(&ending.consented, true);
    assert!(consented.is_empty());
    let log = fake.log.borrow().clone();
    assert!(log.contains(&"stop 10".into()), "{log:?}");
    assert!(!log.iter().any(|l| l == "ask 10" || l == "end 10"), "never signalled: {log:?}");
    assert!(log.contains(&"ask 8".into()) && log.contains(&"ask 12".into()), "the named ones are ended: {log:?}");
}

/// After a chosen quit the app closes without asking about unsaved changes again. So it takes no
/// edit while it looks for the programs at work, nor while it asks about them: it would be lost.
#[test]
fn a_window_looking_for_programs_at_work_takes_no_edit() {
    let mut h = crate::scenario::Harness::new();
    h.app.preferences.file_operations_wait = false;
    h.app.run("solid.box", json!({"length": 2, "width": 3, "height": 4})).unwrap();
    h.app.run("file.save_as", json!({"path": h.dir.join("part.sc").to_string_lossy()})).unwrap();
    crate::view_memory::wait_for_pending().unwrap();
    at_quit::set_root(&mut h.app, Some(PathBuf::from("/Applications/SolidCraft.app")));
    h.app.updater.release = Some(Release { tag: "v999.0.0".into(), ..release() });
    crate::documents::request_quit(&mut h.app);
    assert!(h.app.quit_requested, "a saved design has nothing to ask about");
    let edits = |app: &mut crate::SolveApp| {
        for (id, params) in [("solid.box", json!({"length": 1, "width": 1, "height": 1})), ("edit.undo", json!({}))] {
            assert!(app.run(id, params).is_err(), "{id} would be lost");
        }
        assert!(!app.session.is_dirty(), "nothing changed");
    };
    assert!(!at_quit::settled(&h.app) && !at_quit::asking(&h.app), "the look is still to come");
    edits(&mut h.app);
    at_quit::decide(&mut h.app, Some(others::AtQuit { end: Vec::new(), ask: vec![nobody(u32::MAX - 13)] }));
    assert!(at_quit::asking(&h.app));
    edits(&mut h.app);
    // An agent's edit is refused, and one that was waiting for its turn never runs.
    let a_box =
        || crate::control::ControlRequest::new("engine.execute", json!({"command": "solid.box", "params": {"length": 1, "width": 1, "height": 1}}));
    let (tx, rx) = std::sync::mpsc::channel();
    h.app.control_rx = Some(rx);
    let ((sent, refused), (waiting, unanswered)) = (a_box(), a_box());
    tx.send(sent).unwrap();
    h.app.control_held.push_back(waiting);
    // The answer still counts, and the window closes.
    h.frames(2);
    assert_eq!(refused.try_recv().unwrap()["ok"], false);
    let at = h.widget("Leave them running").unwrap();
    h.call("ui.click", json!({"x": at[0], "y": at[1]}));
    h.frames(2);
    crate::view_memory::wait_for_pending().unwrap();
    assert!(h.app.ready_to_quit());
    // Nor does either run in the frames until the host has closed the window.
    h.frames(3);
    assert!(unanswered.try_recv().is_err() && !h.app.session.is_dirty());
    assert!(h.app.run("solid.box", json!({"length": 1, "width": 1, "height": 1})).is_err());
}

/// Nor does a design in another tab change after a chosen quit: not by a change that was being
/// computed for it, nor by one waiting in its own queue, where its assistant puts them.
#[test]
fn a_quit_takes_no_change_for_a_design_in_another_tab() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.preferences.file_operations_wait = false;
    h.app.preferences.agent_off_thread = true;
    crate::documents::open_tab(&mut h.app, solidcraft_engine::Session::default()).unwrap();
    h.app.run("solid.box", json!({"length": 2, "width": 3, "height": 4})).unwrap();
    h.app.run("file.save_as", json!({"path": h.dir.join("behind.sc").to_string_lossy()})).unwrap();
    crate::view_memory::wait_for_pending().unwrap();
    h.app.session.settle_feature_checks(true);
    let (tab, document) = (h.app.docs.current_tab(), h.app.session.document_id.clone());
    crate::documents::switch(&mut h.app, 0);
    h.frames(2);
    h.app.apply_off_thread = Some(std::time::Duration::ZERO);
    let request = |command: &str, params: serde_json::Value| {
        crate::control::ControlRequest::new("engine.execute", json!({"command": command, "params": params, "document": document}))
    };
    let a_box = || request("solid.box", json!({"corner": [20, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new_body"}));
    let (tx, rx) = std::sync::mpsc::channel();
    h.app.control_rx = Some(rx);
    let (computed, computed_reply) = a_box();
    tx.send(computed).unwrap();
    let ctx = h.ctx.clone();
    h.app.drain_control(&ctx);
    let (queued, queued_reply) = a_box();
    let (restore, restore_reply) = request("edit.restore_checkpoint", json!({"name": "before"}));
    let (read, read_reply) = request("inspect.measure", json!({}));
    let jobs = &mut h.app.docs.slot_for_tab_mut(tab).unwrap().jobs.chat_jobs;
    assert!(jobs.job.is_some(), "the change is computed beside the window");
    jobs.held.extend([queued, restore, read]);
    crate::documents::request_quit(&mut h.app);
    assert!(h.app.quit_under_way(), "both designs are saved: there is nothing to ask");
    let mut answer = |reply: &std::sync::mpsc::Receiver<serde_json::Value>| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            h.frames(1);
            if let Ok(got) = reply.try_recv() {
                break got;
            }
            assert!(std::time::Instant::now() < deadline, "answered");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    };
    for reply in [&computed_reply, &queued_reply, &restore_reply] {
        let got = answer(reply);
        assert!(got["ok"] == false && got["error"].as_str().unwrap().contains("is closing"), "{got}");
    }
    assert_eq!(answer(&read_reply)["ok"], true, "a question about the design is still answered");
    let behind = &h.app.docs.slot_for_tab_mut(tab).unwrap().session;
    assert!(behind.doc.features.len() == 1 && !behind.is_dirty(), "the design behind is as it was saved");
}

/// With no update waiting, a quit looks for nothing except where there are Quick Look
/// extensions to end (macOS): elsewhere the window closes at once.
#[test]
fn a_quit_with_no_update_waiting_looks_only_on_macos() {
    let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    at_quit::set_root(&mut app, Some(PathBuf::from("/opt/solidcraft")));
    app.docs.quit_chosen = true;
    app.quit_requested = true;
    assert_eq!(at_quit::settled(&app), !cfg!(target_os = "macos"));
    app.updater.release = Some(Release { tag: "v999.0.0".into(), ..release() });
    assert!(!at_quit::settled(&app), "an update waits: it looks");
}
