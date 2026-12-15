use super::install::*;
use super::{Asset, FetchError, InstallKind, Release};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// A key pair made with `minisign -G -W` for these tests, and its signature of [`SIGNED_SUMS`]
/// with the trusted comment "SolidCraft v9.9.9".
const TEST_KEY: &str = "RWSnDqhIJ/zGKMSbsGUl4/prZLXqi3PwpEeY/D8gvdsEUeZRO9yWCoSM";
const SIGNED_SUMS: &str = "aaaa  solidcraft-linux-x86_64.AppImage\n";
const SIGNATURE: &str = "untrusted comment: signature from minisign secret key\nRUSnDqhIJ/zGKEyvbowsT8vEGvdv2OL9Rwv4bo2m7pJC54t2UQWXjU0+V7ayPB0Okk1teY53qZSTugz2Dnko35A3Xc1jdNFZCwU=\ntrusted comment: SolidCraft v9.9.9\npCRA0RNYxyt4SSqLbfI3p00xsCE4Rt8ixJWAQfoyb226cz/XdS7A2PRdG7hFmRmfg4h6zmtIt3iRLSKjk6RsAQ==\n";

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-update-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn checksum_lists_are_read() {
    let h = "a".repeat(64);
    let sums = format!(
        "{h}  solidcraft-linux-x86_64.AppImage\n{}  *solidcraft-windows-x64.msi\nnot a line\n{}  short.txt\n",
        "B".repeat(64),
        "c".repeat(10)
    );
    assert_eq!(expected_sha256(&sums, "solidcraft-linux-x86_64.AppImage"), Some(h));
    assert_eq!(expected_sha256(&sums, "solidcraft-windows-x64.msi"), Some("b".repeat(64)), "binary-mode marker and upper case");
    assert_eq!(expected_sha256(&sums, "short.txt"), None, "not a SHA-256");
    assert_eq!(expected_sha256(&sums, "solidcraft-linux-x86_64"), None);
}

#[test]
fn signatures_must_match_the_key_the_list_and_the_release() {
    assert_eq!(verify_signature(SIGNED_SUMS.as_bytes(), SIGNATURE, TEST_KEY, "v9.9.9"), Ok(()));
    assert!(verify_signature(SIGNED_SUMS.as_bytes(), SIGNATURE, TEST_KEY, "v9.9.8").is_err(), "an older release's signed list");
    assert!(verify_signature(b"bbbb  solidcraft-linux-x86_64.AppImage\n", SIGNATURE, TEST_KEY, "v9.9.9").is_err(), "a changed list");
    let other = "RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3";
    assert!(verify_signature(SIGNED_SUMS.as_bytes(), SIGNATURE, other, "v9.9.9").is_err(), "another key");
    assert!(verify_signature(SIGNED_SUMS.as_bytes(), "garbage", TEST_KEY, "v9.9.9").is_err());
}

#[test]
fn methods_per_installation() {
    let exe = Path::new("/x/solidcraft.exe");
    assert_eq!(method(&InstallKind::AppImage("/a/S.AppImage".into()), Some(exe)), Some(Method::AppImage("/a/S.AppImage".into())));
    assert_eq!(method(&InstallKind::WindowsMsi, Some(exe)), Some(Method::Msi { per_user: false }));
    assert_eq!(method(&InstallKind::WindowsMsiPerUser, Some(exe)), Some(Method::Msi { per_user: true }));
    assert_eq!(method(&InstallKind::WindowsPortable, Some(exe)), Some(Method::PortableZip(exe.into())));
    assert_eq!(method(&InstallKind::WindowsExe, Some(exe)), Some(Method::Exe(exe.into())));
    assert_eq!(method(&InstallKind::MacApp("/A/S.app".into()), Some(exe)), Some(Method::Dmg));
    for never in [
        InstallKind::Flatpak("id".into()),
        InstallKind::Snap { store: true },
        InstallKind::Snap { store: false },
        InstallKind::Deb { repo: true },
        InstallKind::Deb { repo: false },
        InstallKind::Rpm,
        InstallKind::Other,
        InstallKind::Dev,
    ] {
        assert_eq!(method(&never, Some(exe)), None, "{never:?} is never replaced in place");
    }
    // A release-named folder that is not on disk is still the archive's own top folder.
    let named = Path::new("/no-such-solidcraft-dir/solidcraft-0.1.0-linux-x86_64/bin/solidcraft");
    assert!(!named.exists(), "this path must stay missing so the name is what the check sees");
    assert_eq!(
        method(&InstallKind::LinuxTarball, Some(named)),
        Some(Method::Tarball(PathBuf::from("/no-such-solidcraft-dir/solidcraft-0.1.0-linux-x86_64")))
    );
    assert_eq!(
        method(&InstallKind::LinuxTarball, Some(Path::new("/no-such-solidcraft-dir/solidcraft-0.1.0/bin/solidcraft"))),
        None,
        "a folder that is not named like a release, and is not on disk, is not replaced"
    );
    assert_eq!(tarball_prefix(Path::new("/opt/solidcraft")), Some(PathBuf::from("/opt")), "a program not inside bin/");
    assert_eq!(tarball_prefix(Path::new("/solidcraft")), None, "the filesystem root is not an install folder");
    assert_eq!(method(&InstallKind::LinuxTarball, Some(Path::new("/opt/bin/solidcraft"))), None, "a top-level folder is not replaced");
    assert_eq!(method(&InstallKind::LinuxTarball, Some(Path::new("/x/solidcraft.exe"))), None, "a top-level folder is not replaced");
    assert_eq!(method(&InstallKind::LinuxTarball, None), None, "no program path, so no folder to replace");
}

const BASE: &str = "https://github.com/bherbruck/solidcraft/releases/download/v9.9.9/";

fn release_with(assets: &[(&str, usize)]) -> Release {
    Release {
        tag: "v9.9.9".into(),
        name: "SolidCraft v9.9.9".into(),
        notes: String::new(),
        page: "https://github.com/bherbruck/solidcraft/releases/tag/v9.9.9".into(),
        assets: assets.iter().map(|(n, size)| Asset { name: n.to_string(), url: format!("{BASE}{n}"), size: *size as u64 }).collect(),
        from_feed: false,
    }
}

/// A network that serves `files` by name.
fn net(files: Vec<(String, Vec<u8>)>) -> Net {
    let files = Arc::new(files);
    let f2 = files.clone();
    let find = move |files: &[(String, Vec<u8>)], url: &str| files.iter().find(|(n, _)| url == format!("{BASE}{n}")).map(|(_, b)| b.clone());
    let find2 = find;
    Net {
        feed: None,
        feed_url: None,
        get: Arc::new(move |url: &str| find(&files, url).ok_or_else(|| FetchError::Failed(format!("404 {url}")))),
        download: Arc::new(move |url: &str, to: &Path, progress: &dyn Fn(u64, Option<u64>) -> bool| {
            let body = find2(&f2, url).ok_or_else(|| FetchError::Failed(format!("404 {url}")))?;
            let mut file = std::fs::File::create(to).map_err(|e| FetchError::Failed(e.to_string()))?;
            for chunk in body.chunks(4) {
                file.write_all(chunk).map_err(|e| FetchError::Failed(e.to_string()))?;
                if !progress(chunk.len() as u64, Some(body.len() as u64)) {
                    return Err(FetchError::Failed("cancelled".into()));
                }
            }
            Ok(())
        }),
    }
}

#[test]
fn an_appimage_is_replaced_only_when_it_verifies() {
    let dir = scratch("appimage");
    let target = dir.join("SolidCraft.AppImage");
    std::fs::write(&target, b"old version").unwrap();
    let new = b"new version".to_vec();
    let name = "solidcraft-linux-x86_64.AppImage";
    let kind = InstallKind::AppImage(target.clone());
    let m = Method::AppImage(target.clone());
    let r = release_with(&[(name, new.len()), (SUMS, 100)]);

    // A package that doesn't match the list: deleted, the old one untouched.
    let wrong = format!("{}  {name}\n", hex(b"something else"));
    let n = net(vec![(name.into(), new.clone()), (SUMS.into(), wrong.into_bytes())]);
    let err = run(&r, &kind, &m, "x86_64", &n, &dir.join("staging"), &Progress::default()).unwrap_err();
    assert!(err.contains("doesn't match"), "{err}");
    assert_eq!(std::fs::read(&target).unwrap(), b"old version");
    assert!(!dir.join("SolidCraft.AppImage.update").exists(), "the bad download is deleted");

    // Not listed at all.
    let n = net(vec![(name.into(), new.clone()), (SUMS.into(), b"".to_vec())]);
    assert!(run(&r, &kind, &m, "x86_64", &n, &dir, &Progress::default()).unwrap_err().contains("doesn't list"));
    // No checksum list in the release: refused before downloading.
    let bare = release_with(&[(name, new.len())]);
    assert!(run(&bare, &kind, &m, "x86_64", &n, &dir, &Progress::default()).unwrap_err().contains(SUMS));

    // Cancelled before any network work: nothing changes.
    let good = format!("{}  {name}\n", hex(&new));
    let n = net(vec![(name.into(), new.clone()), (SUMS.into(), good.clone().into_bytes())]);
    let p = Progress::default();
    p.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    let err = run(&r, &kind, &m, "x86_64", &n, &dir, &p).unwrap_err();
    assert!(err.contains("cancelled"), "{err}");
    assert_eq!(std::fs::read(&target).unwrap(), b"old version");

    // Cancel during the checksum GET: package download never starts (#8908).
    let progress = Arc::new(Progress::default());
    let flag = progress.clone();
    let downloaded = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let hit = downloaded.clone();
    let files = Arc::new(vec![(name.into(), new.clone()), (SUMS.into(), good.clone().into_bytes())]);
    let f2 = files.clone();
    let find = |files: &[(String, Vec<u8>)], url: &str| files.iter().find(|(n, _)| url == format!("{BASE}{n}")).map(|(_, b)| b.clone());
    let n = Net {
        feed: None,
        feed_url: None,
        get: Arc::new(move |url: &str| {
            let body = find(&files, url).ok_or_else(|| FetchError::Failed(format!("404 {url}")))?;
            if url.ends_with(SUMS) {
                flag.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            Ok(body)
        }),
        download: Arc::new(move |url: &str, to: &Path, _| {
            hit.store(true, std::sync::atomic::Ordering::Relaxed);
            let body = find(&f2, url).ok_or_else(|| FetchError::Failed(format!("404 {url}")))?;
            std::fs::write(to, body).map_err(|e| FetchError::Failed(e.to_string()))
        }),
    };
    let err = run(&r, &kind, &m, "x86_64", &n, &dir, &progress).unwrap_err();
    assert!(err.contains("cancelled"), "{err}");
    assert!(!downloaded.load(std::sync::atomic::Ordering::Relaxed), "package must not start after Cancel");
    assert_eq!(std::fs::read(&target).unwrap(), b"old version");

    // Verified: renamed over the old one, executable, restart offered.
    let out = run(&r, &kind, &m, "x86_64", &n, &dir, &Progress::default()).unwrap();
    assert_eq!(out, Outcome::Restart(target.clone()));
    assert_eq!(std::fs::read(&target).unwrap(), new);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&target).unwrap().permissions().mode() & 0o777, 0o755);
    }
    assert_eq!(std::fs::read_dir(&dir).unwrap().filter_map(Result::ok).filter(|e| e.file_name().to_string_lossy().ends_with(".update")).count(), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_portable_zip_swaps_both_executables() {
    let dir = scratch("portable");
    let exe = dir.join("solidcraft.exe");
    std::fs::write(&exe, b"old app").unwrap();
    std::fs::write(dir.join("solidcraft-cli.exe"), b"old cli").unwrap();
    let mut zip_bytes = Vec::new();
    {
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(&mut zip_bytes));
        let o = zip::write::SimpleFileOptions::default();
        z.add_directory("solidcraft-9.9.9-windows-x64-portable/", o).unwrap();
        for (n, b) in [("solidcraft.exe", &b"new app"[..]), ("solidcraft-cli.exe", b"new cli"), ("README.md", b"readme")] {
            z.start_file(format!("solidcraft-9.9.9-windows-x64-portable/{n}"), o).unwrap();
            z.write_all(b).unwrap();
        }
        z.finish().unwrap();
    }
    let name = "solidcraft-windows-x64-portable.zip";
    let r = release_with(&[(name, zip_bytes.len()), (SUMS, 100)]);
    let n = net(vec![(name.into(), zip_bytes.clone()), (SUMS.into(), format!("{}  {name}\n", hex(&zip_bytes)).into_bytes())]);
    let out =
        run(&r, &InstallKind::WindowsPortable, &Method::PortableZip(exe.clone()), "x86_64", &n, &dir.join("staging"), &Progress::default()).unwrap();
    assert_eq!(out, Outcome::Restart(exe.clone()));
    assert_eq!(std::fs::read(&exe).unwrap(), b"new app");
    assert_eq!(std::fs::read(dir.join("solidcraft-cli.exe")).unwrap(), b"new cli");
    assert!(!dir.join("staging").join(name).exists(), "the zip is removed");
    // A zip without the app is refused and changes nothing.
    std::fs::write(dir.join("empty.zip"), {
        let mut b = Vec::new();
        zip::ZipWriter::new(std::io::Cursor::new(&mut b)).finish().unwrap();
        b
    })
    .unwrap();
    assert!(apply(&Method::PortableZip(exe.clone()), &dir.join("empty.zip")).is_err());
    assert_eq!(std::fs::read(&exe).unwrap(), b"new app");
    // The moved-aside executable of an update goes at the next start.
    std::fs::write(dir.join("solidcraft.exe.old"), b"x").unwrap();
    clean_up_after_update(Some(&exe));
    assert!(!dir.join("solidcraft.exe.old").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_lone_exe_takes_the_app_out_of_the_portable_zip() {
    let dir = scratch("lone-exe");
    let exe = dir.join("SolidCraft-9.9.8-windows-x64.exe");
    std::fs::write(&exe, b"MZ old app").unwrap();
    let mut zip_bytes = Vec::new();
    {
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(&mut zip_bytes));
        let o = zip::write::SimpleFileOptions::default();
        for (n, b) in [("solidcraft.exe", &b"MZ new app"[..]), ("solidcraft-cli.exe", b"MZ new cli")] {
            z.start_file(format!("solidcraft-9.9.9-windows-x64-portable/{n}"), o).unwrap();
            z.write_all(b).unwrap();
        }
        z.finish().unwrap();
    }
    let name = "solidcraft-windows-x64-portable.zip";
    let r = release_with(&[(name, zip_bytes.len()), ("SolidCraft-9.9.9-windows-x64.exe", 10), (SUMS, 100)]);
    let n = net(vec![(name.into(), zip_bytes.clone()), (SUMS.into(), format!("{}  {name}\n", hex(&zip_bytes)).into_bytes())]);
    let out = run(&r, &InstallKind::WindowsExe, &Method::Exe(exe.clone()), "x86_64", &n, &dir.join("staging"), &Progress::default()).unwrap();
    assert_eq!(out, Outcome::Restart(exe.clone()));
    assert_eq!(std::fs::read(&exe).unwrap(), b"MZ new app");
    // Only the app: no CLI appears beside a lone .exe, and neither the zip nor a part file stays.
    let mut left: Vec<String> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    left.sort();
    assert_eq!(left, ["SolidCraft-9.9.8-windows-x64.exe"]);
    // A zip without the app is refused and changes nothing.
    let empty = dir.join("empty.zip");
    std::fs::write(&empty, {
        let mut b = Vec::new();
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(&mut b));
        z.start_file("README.md", zip::write::SimpleFileOptions::default()).unwrap();
        z.finish().unwrap();
        b
    })
    .unwrap();
    assert!(apply(&Method::Exe(exe.clone()), &empty).is_err());
    assert_eq!(std::fs::read(&exe).unwrap(), b"MZ new app");
    // A raw .exe (a release without the zip) still replaces it as it is.
    let raw = dir.join("raw.exe");
    std::fs::write(&raw, b"MZ newer app").unwrap();
    assert_eq!(apply(&Method::Exe(exe.clone()), &raw).unwrap(), Outcome::Restart(exe.clone()));
    assert_eq!(std::fs::read(&exe).unwrap(), b"MZ newer app");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn installers_and_disk_images_are_handed_over() {
    let dir = scratch("msi");
    let pkg = dir.join("solidcraft-windows-x64.msi");
    std::fs::write(&pkg, b"msi").unwrap();
    assert_eq!(
        apply(&Method::Msi { per_user: false }, &pkg).unwrap(),
        Outcome::Installer("msiexec".into(), vec!["/i".into(), pkg.to_string_lossy().to_string(), "/passive".into(), "REBOOT=ReallySuppress".into()],)
    );
    // "Just for me": the same command in the per-user context.
    assert_eq!(
        apply(&Method::Msi { per_user: true }, &pkg).unwrap(),
        Outcome::Installer(
            "msiexec".into(),
            vec![
                "/i".into(),
                pkg.to_string_lossy().to_string(),
                "/passive".into(),
                "REBOOT=ReallySuppress".into(),
                "ALLUSERS=2".into(),
                "MSIINSTALLPERUSER=1".into()
            ],
        )
    );
    assert_eq!(apply(&Method::Dmg, &pkg).unwrap(), Outcome::DmgReady(pkg.clone()));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A verified DMG does not launch Finder while SolidCraft still owns its executable.
/// The host starts this helper on exit; it waits for that process to finish first.
#[test]
fn macos_disk_image_opens_only_after_the_running_process_exits() {
    let dmg = Path::new("/var/tmp/SolidCraft 0.45's update.dmg");
    let (program, arguments) = open_dmg_after_exit(dmg, 12345);
    assert_eq!(program, Path::new("/bin/sh"));
    assert_eq!(arguments[0], "-c");
    assert!(arguments[1].contains("kill -0"));
    assert!(arguments[1].contains("exec /usr/bin/open"));
    assert_eq!(&arguments[2..], ["solidcraft-dmg-update", "12345", "/var/tmp/SolidCraft 0.45's update.dmg"]);
    assert!(!arguments[1].contains(dmg.to_str().unwrap()), "paths are arguments, never shell code");
}

/// The disk image a verified update opens carries the quarantine mark a browser download would,
/// so Gatekeeper checks the app in it on its first launch; an image that can't be marked is never
/// opened.
#[test]
fn macos_disk_image_is_quarantined_before_finder_opens_it() {
    let (_, arguments) = open_dmg_after_exit(Path::new("/var/tmp/update.dmg"), 1);
    let script = &arguments[1];
    let mark = script.find("/usr/bin/xattr -w com.apple.quarantine").expect("the image is quarantined");
    let open = script.find("exec /usr/bin/open").expect("Finder opens the image");
    let waited = script.find("kill -0").expect("the helper waits for SolidCraft to exit");
    assert!(waited < mark && mark < open, "{script}");
    assert!(script[mark..open].contains("\"$2\" || exit 1"), "the image it marks is the one opened, and a failed mark stops: {script}");
    // The value's format: flags;hex time;agent;
    assert!(script[mark..open].contains("\"0081;$(printf %x \"$(date +%s)\");SolidCraft;\""), "{script}");
    #[cfg(unix)]
    {
        let parsed = std::process::Command::new("/bin/sh").args(["-n", "-c", script]).status().unwrap();
        assert!(parsed.success(), "the helper is valid shell: {script}");
    }
}

#[test]
fn windows_installer_is_followed_by_the_new_version() {
    let args =
        vec!["/i".to_string(), r"C:\Users\a b\Temp\solidcraft-update\x.msi".to_string(), "/passive".to_string(), "REBOOT=ReallySuppress".to_string()];
    let (program, out) = relaunch_after(Path::new("msiexec"), &args, Path::new(r"C:\Program Files\SolidCraft\it's.exe"));
    assert_eq!(program, PathBuf::from("powershell"));
    assert_eq!(
        out.last().unwrap(),
        &concat!(
            r#"Start-Process -FilePath 'msiexec' -ArgumentList '/i','"C:\Users\a b\Temp\solidcraft-update\x.msi"','/passive','REBOOT=ReallySuppress' -Wait; "#,
            r"Start-Process -FilePath 'C:\Program Files\SolidCraft\it''s.exe'"
        )
    );
    assert!(out.iter().any(|a| a == "-Command"));
}

/// The passive Windows update cannot reboot the user's PC even when another SolidCraft
/// executable keeps an MSI file locked. This is a command contract, not a live Windows test.
#[test]
fn windows_passive_update_always_suppresses_system_reboot() {
    let pkg = Path::new(r"C:\Users\a b\Temp\solidcraft-update\x.msi");
    let Outcome::Installer(program, args) = apply(&Method::Msi { per_user: false }, pkg).unwrap() else { panic!("expected MSI command") };
    assert_eq!(program, PathBuf::from("msiexec"));
    assert_eq!(&args[0..3], ["/i", pkg.to_str().unwrap(), "/passive"]);
    assert!(args.iter().any(|arg| arg == "REBOOT=ReallySuppress"));
    assert_eq!(args.iter().filter(|arg| arg.starts_with("REBOOT=")).count(), 1);
    let (_, command) = relaunch_after(&program, &args, Path::new(r"C:\Program Files\SolidCraft\solidcraft.exe"));
    assert!(command.last().unwrap().contains("'REBOOT=ReallySuppress'"), "suppression survives the PowerShell relaunch");
}

#[test]
fn an_updated_appimage_takes_the_release_file_name() {
    let new = |p: &str| release_named(Path::new(p), "v0.17.0", "x86_64");
    assert_eq!(new("/a/solidcraft-0.16.2-linux-x86_64.AppImage"), Path::new("/a/solidcraft-0.17.0-linux-x86_64.AppImage"));
    assert_eq!(
        new("/a/solvecraft-0.9.0-linux-x86_64.AppImage"),
        Path::new("/a/solvecraft-0.9.0-linux-x86_64.AppImage"),
        "not a release name of ours"
    );
    assert_eq!(new("/a/SolidCraft.AppImage"), Path::new("/a/SolidCraft.AppImage"), "a name the user chose");
    assert_eq!(new("/a/solidcraft-linux-x86_64.AppImage"), Path::new("/a/solidcraft-linux-x86_64.AppImage"), "no version in it");
    assert_eq!(new("/a/solidcraft-0.16.2-linux-x86_64.AppImage.bak"), Path::new("/a/solidcraft-0.16.2-linux-x86_64.AppImage.bak"));

    // End to end: the old versioned file is gone, the new one has the release's name and works.
    let dir = scratch("appimage-name");
    let old = dir.join("solidcraft-9.9.8-linux-x86_64.AppImage");
    std::fs::write(&old, b"old version").unwrap();
    let name = "solidcraft-linux-x86_64.AppImage";
    let content = b"new version".to_vec();
    let r = release_with(&[(name, content.len()), (SUMS, 100)]);
    let sums = format!("{}  {name}\n", hex(&content));
    let n = net(vec![(name.into(), content.clone()), (SUMS.into(), sums.into_bytes())]);
    let kind = InstallKind::AppImage(old.clone());
    let out = run(&r, &kind, &Method::AppImage(old.clone()), "x86_64", &n, &dir, &Progress::default()).unwrap();
    let want = dir.join("solidcraft-9.9.9-linux-x86_64.AppImage");
    assert_eq!(out, Outcome::Restart(want.clone()));
    assert_eq!(std::fs::read(&want).unwrap(), content);
    assert!(!old.exists());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "nothing else is left behind");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn installation_refreshes_the_release_and_verifies_the_final_package() {
    let dir = scratch("refresh");
    let target = dir.join("SolidCraft.AppImage");
    let name = "solidcraft-linux-x86_64.AppImage";
    let shown = release_with(&[(name, 3), (SUMS, 100)]);
    let base = "https://github.com/tangency-labs/solidcraft/releases/download/v10.0.0/";
    let feed = serde_json::json!({
        "tag_name": "v10.0.0",
        "assets": [
            {"name": name, "browser_download_url": format!("{base}{name}"), "size": 3},
            {"name": SUMS, "browser_download_url": format!("{base}{SUMS}")}
        ]
    })
    .to_string()
    .into_bytes();
    for (case, answer, corrupt, expected, fallback) in [
        ("newest", Ok(feed.clone()), false, "10.0.0", false),
        ("corrupt newest", Ok(feed), true, "10.0.0", false),
        ("offline", Err(FetchError::Failed("offline".into())), false, "9.9.9", true),
        ("rate limited", Err(FetchError::RateLimited { retry_after_s: 60 }), false, "9.9.9", true),
        ("oversized", Ok(vec![b' '; super::MAX_RELEASE_BYTES + 1]), false, "9.9.9", true),
        ("older", Ok(br#"{"tag_name":"v9.9.8"}"#.to_vec()), false, "9.9.9", false),
    ] {
        std::fs::write(&target, b"old").unwrap();
        let chosen_base = if expected == "10.0.0" { base } else { BASE };
        let n = Net {
            feed: None,
            feed_url: None,
            get: Arc::new(move |url| {
                if url == super::LATEST_API {
                    return answer.clone();
                }
                assert_eq!(url, format!("{chosen_base}{SUMS}"), "checksums from the chosen release");
                Ok(format!("{}  {name}\n", hex(if corrupt { b"bad" } else { b"new" })).into_bytes())
            }),
            download: Arc::new(move |url, to, report| {
                assert_eq!(url, format!("{chosen_base}{name}"), "package from the chosen release");
                std::fs::write(to, b"new").unwrap();
                assert!(report(3, Some(3)));
                Ok(())
            }),
        };
        let p = Progress::default();
        let result = run(&shown, &InstallKind::AppImage(target.clone()), &Method::AppImage(target.clone()), "x86_64", &n, &dir, &p);
        let (selected, used_fallback) = p.selection().unwrap();
        assert_eq!(selected.version(), expected, "{case}");
        assert_eq!(used_fallback, fallback, "{case}");
        assert_eq!(
            p.message(),
            solidcraft_ui_text::format(if fallback { "update.refresh_fallback" } else { "update.refresh_selected" }, &[("version", expected)]),
            "{case}"
        );
        if corrupt {
            assert!(result.unwrap_err().contains("doesn't match"));
            assert_eq!(std::fs::read(&target).unwrap(), b"old");
        } else {
            assert_eq!(result.unwrap(), Outcome::Restart(target.clone()), "{case}");
            assert_eq!(std::fs::read(&target).unwrap(), b"new");
        }
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// An organization's feed on its own server: the package and `SHA256SUMS.txt` come from there, and
/// the package is checked against that list like any other.
mod feed {
    use super::*;

    const FEED: &str = "https://updates.example.org/solidcraft/latest.json";
    const HOME: &str = "https://updates.example.org/solidcraft/1.2.3/";
    const NAME: &str = "solidcraft-linux-x86_64.AppImage";

    fn feed_json(with_sums: bool) -> Vec<u8> {
        let mut assets = vec![serde_json::json!({"name": NAME, "browser_download_url": format!("{HOME}{NAME}"), "size": 3})];
        if with_sums {
            assets.push(serde_json::json!({"name": SUMS, "browser_download_url": format!("{HOME}{SUMS}")}));
        }
        serde_json::json!({"tag_name": "v10.0.0", "assets": assets}).to_string().into_bytes()
    }

    /// Runs an update with `feed` answering at [`FEED`]; returns the result, the URLs asked and the URLs downloaded.
    fn update(feed: Result<Vec<u8>, FetchError>, sums: String, tag: &str) -> (Result<Outcome, String>, Vec<String>, Vec<String>, PathBuf) {
        let dir = scratch(tag);
        let target = dir.join("SolidCraft.AppImage");
        std::fs::write(&target, b"old").unwrap();
        let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
        let downloaded = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (a, d) = (asked.clone(), downloaded.clone());
        let n = Net {
            feed: None,
            feed_url: Some(FEED.into()),
            get: Arc::new(move |url| {
                a.lock().unwrap().push(url.to_string());
                match url {
                    FEED => feed.clone(),
                    u if u == format!("{HOME}{SUMS}") => Ok(sums.clone().into_bytes()),
                    u if u == crate::update::LATEST_API => Ok(serde_json::json!({"tag_name": "v9.9.9", "assets": []}).to_string().into_bytes()),
                    other => Err(FetchError::Failed(format!("404 {other}"))),
                }
            }),
            download: Arc::new(move |url, to, report| {
                d.lock().unwrap().push(url.to_string());
                std::fs::write(to, b"new").unwrap();
                assert!(report(3, Some(3)));
                Ok(())
            }),
        };
        let shown = release_with(&[(NAME, 3), (SUMS, 100)]);
        let result = run(&shown, &InstallKind::AppImage(target.clone()), &Method::AppImage(target.clone()), "x86_64", &n, &dir, &Progress::default());
        let (asked, downloaded) = (asked.lock().unwrap().clone(), downloaded.lock().unwrap().clone());
        (result, asked, downloaded, target)
    }

    #[test]
    fn the_package_and_its_checksums_come_from_the_feed_and_must_match() {
        let (result, asked, downloaded, target) = update(Ok(feed_json(true)), format!("{}  {NAME}\n", hex(b"new")), "feed-good");
        assert_eq!(result.unwrap(), Outcome::Restart(target.clone()));
        assert_eq!(std::fs::read(&target).unwrap(), b"new");
        assert_eq!(asked, [FEED.to_string(), format!("{HOME}{SUMS}")], "GitHub is never asked");
        assert_eq!(downloaded, [format!("{HOME}{NAME}")]);
        let _ = std::fs::remove_dir_all(target.parent().unwrap());
    }

    #[test]
    fn a_package_that_does_not_match_the_feeds_checksums_is_deleted() {
        let (result, _, _, target) = update(Ok(feed_json(true)), format!("{}  {NAME}\n", hex(b"something else")), "feed-bad");
        assert!(result.unwrap_err().contains("doesn't match"));
        assert_eq!(std::fs::read(&target).unwrap(), b"old");
        assert_eq!(std::fs::read_dir(target.parent().unwrap()).unwrap().count(), 1, "the download is deleted");
        let _ = std::fs::remove_dir_all(target.parent().unwrap());
    }

    #[test]
    fn a_feed_that_does_not_list_the_checksums_is_not_trusted_and_a_checksum_list_is_always_needed() {
        // The feed names no SHA256SUMS.txt: it counts as failed, GitHub is asked instead (its answer
        // is not newer than the release shown), and nothing is ever installed from the feed.
        let (result, asked, downloaded, target) = update(Ok(feed_json(false)), String::new(), "feed-nosums");
        assert!(result.is_err(), "no checksum list, no installation");
        assert_eq!(asked, [FEED.to_string()], "GitHub is never asked");
        assert!(asked.iter().all(|u| !u.starts_with(HOME)), "nothing is fetched from the feed's server");
        assert!(downloaded.is_empty());
        assert_eq!(std::fs::read(&target).unwrap(), b"old");
        let _ = std::fs::remove_dir_all(target.parent().unwrap());
    }

    fn updating(
        shown: &Release,
        get: impl Fn(&str) -> Result<Vec<u8>, FetchError> + Send + Sync + 'static,
        tag: &str,
    ) -> (Result<Outcome, String>, Progress) {
        let dir = scratch(tag);
        let target = dir.join("SolidCraft.AppImage");
        std::fs::write(&target, b"old").unwrap();
        let n = Net {
            feed: None,
            feed_url: Some(FEED.into()),
            get: Arc::new(get),
            download: Arc::new(|_, to, _| std::fs::write(to, b"new").map_err(|e| FetchError::Failed(e.to_string()))),
        };
        let progress = Progress::default();
        let result = run(shown, &InstallKind::AppImage(target.clone()), &Method::AppImage(target), "x86_64", &n, &dir, &progress);
        let _ = std::fs::remove_dir_all(&dir);
        (result, progress)
    }

    #[test]
    fn a_feed_down_at_update_now_fails_the_install_and_github_is_never_asked() {
        // The window shows the feed's release; the feed is down at Update now; GitHub lists a newer one.
        let sums = format!("{}  {NAME}\n", hex(b"new")).into_bytes();
        let shown = Release::parse_feed(&feed_json(true)).unwrap();
        let (result, progress) = updating(
            &shown,
            move |url| match url {
                FEED => Err(FetchError::Failed("no route".into())),
                u if u == crate::update::LATEST_API => Ok(serde_json::json!({"tag_name": "v99.0.0", "assets": []}).to_string().into_bytes()),
                u if u == format!("{HOME}{SUMS}") => Ok(sums.clone()),
                other => Err(FetchError::Failed(format!("404 {other}"))),
            },
            "feed-then-github",
        );
        let message = result.unwrap_err();
        assert!(message.contains("update feed failed"), "{message}");
        assert!(progress.selection().is_none(), "nothing was selected");
    }

    #[test]
    fn a_working_feed_decides_what_is_installed_even_when_it_rolled_back() {
        // Shown v10.0.0; the feed now names v9.0.0, still newer than this build.
        let rolled = String::from_utf8(feed_json(true)).unwrap().replace("v10.0.0", "v9.0.0").into_bytes();
        let sums = format!("{}  {NAME}\n", hex(b"new")).into_bytes();
        let shown = Release::parse_feed(&feed_json(true)).unwrap();
        let (result, progress) = updating(
            &shown,
            move |url| match url {
                FEED => Ok(rolled.clone()),
                u if u == format!("{HOME}{SUMS}") => Ok(sums.clone()),
                other => Err(FetchError::Failed(format!("404 {other}"))),
            },
            "feed-rollback",
        );
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(progress.selection().unwrap().0.tag, "v9.0.0");
    }

    #[test]
    fn a_failed_feed_fails_the_install_and_github_is_never_asked() {
        let (result, asked, downloaded, target) = update(Err(FetchError::Failed("no route".into())), String::new(), "feed-down");
        assert!(result.is_err() && downloaded.is_empty());
        assert_eq!(asked, [FEED.to_string()], "GitHub is never asked");
        let _ = std::fs::remove_dir_all(target.parent().unwrap());
    }
}

fn gzip_bytes(raw: &[u8]) -> Vec<u8> {
    let mut encoded = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoded.write_all(raw).unwrap();
    encoded.finish().unwrap()
}

/// A ustar archive. `typeflag` is `b'0'` for a file. Used when the `tar` builder would refuse the name.
fn raw_tar(entries: &[(&str, u8, &[u8])]) -> Vec<u8> {
    let mut archive = Vec::new();
    for (name, typeflag, data) in entries {
        assert!(name.len() <= 100, "{name}");
        let mut header = vec![0u8; 512];
        header[..name.len()].copy_from_slice(name.as_bytes());
        let octal = |value: u64, width: usize| {
            let text = format!("{:0width$o}", value, width = width - 1);
            let mut bytes = text.into_bytes();
            bytes.push(0);
            bytes
        };
        header[100..108].copy_from_slice(&octal(0o755, 8));
        header[108..116].copy_from_slice(&octal(0, 8));
        header[116..124].copy_from_slice(&octal(0, 8));
        header[124..136].copy_from_slice(&octal(data.len() as u64, 12));
        header[136..148].copy_from_slice(&octal(0, 12));
        header[148..156].copy_from_slice(b"        ");
        header[156] = *typeflag;
        header[257..262].copy_from_slice(b"ustar");
        header[263] = 0;
        header[264..266].copy_from_slice(b"00");
        let sum: u32 = header.iter().map(|b| u32::from(*b)).sum();
        let checksum = format!("{sum:06o}\0 ");
        header[148..156].copy_from_slice(checksum.as_bytes());
        archive.extend_from_slice(&header);
        archive.extend_from_slice(data);
        archive.extend(std::iter::repeat(0u8).take((512 - (data.len() % 512)) % 512));
    }
    archive.extend(std::iter::repeat(0u8).take(1024));
    archive
}

/// A gzip-compressed tar archive of `files` (`name` is the path inside the archive).
fn gzip_tar(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut raw = Vec::new();
    {
        let mut builder = tar::Builder::new(&mut raw);
        for (name, bytes) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(bytes.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            builder.append_data(&mut header, *name, *bytes).unwrap();
        }
        builder.finish().unwrap();
    }
    gzip_bytes(&raw)
}

fn write_rel(prefix: &Path, rel: &str, bytes: &[u8]) {
    let path = prefix.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

/// The paths a current release `.tar.gz` ships, plus one file from an older app id.
fn write_release_tree(prefix: &Path, program: &[u8]) {
    write_rel(prefix, "bin/solidcraft", program);
    write_rel(prefix, "bin/solidcraft-cli", b"cli");
    write_rel(prefix, "bin/solvecraft-cli", b"old-cli");
    write_rel(prefix, "lib/solidcraft/SolidCraft.sym.gz", b"syms");
    write_rel(prefix, "share/applications/io.tangencylabs.solidcraft.desktop", b"desktop");
    write_rel(prefix, "share/applications/io.tangencylabs.solidcraft.workshop-links.desktop", b"links");
    write_rel(prefix, "share/applications/ai.storyteller.solvecraft.desktop", b"legacy");
    write_rel(prefix, "share/mime/packages/io.tangencylabs.solidcraft.xml", b"mime");
    write_rel(prefix, "share/metainfo/io.tangencylabs.solidcraft.metainfo.xml", b"meta");
    write_rel(prefix, "share/metainfo/ai.storyteller.solidcraft.metainfo.xml", b"old-meta");
    write_rel(prefix, "share/icons/hicolor/48x48/apps/io.tangencylabs.solidcraft.png", b"icon");
    write_rel(prefix, "share/icons/hicolor/48x48/mimetypes/io.tangencylabs.solidcraft.part.png", b"part");
    write_rel(prefix, "share/icons/hicolor/48x48/mimetypes/io.tangencylabs.solidcraft.drawing-template.png", b"template");
    write_rel(prefix, "share/doc/solidcraft/README.md", b"readme");
    write_rel(prefix, "share/doc/solidcraft/LICENSE-MIT", b"mit");
    write_rel(prefix, "share/doc/solidcraft/LICENSE-APACHE", b"apache");
    write_rel(prefix, "share/doc/solidcraft/NOTICE", b"notice");
    write_rel(prefix, "share/doc/solidcraft/THIRD-PARTY-LICENSES.txt", b"third");
}

#[test]
fn a_tarball_replaces_its_install_folder_only_when_it_verifies() {
    let dir = scratch("tarball");
    // The name is not `solidcraft-<version>-linux-<arch>`. The folder holds only release files, so
    // it is still an unpacked release.
    let prefix = dir.join("solidcraft-9.9.8");
    let exe = prefix.join("bin").join("solidcraft");
    std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
    std::fs::write(&exe, b"old version").unwrap();
    std::fs::write(prefix.join("bin").join("solidcraft-cli"), b"old cli").unwrap();
    assert_eq!(method(&InstallKind::LinuxTarball, Some(&exe)), Some(Method::Tarball(prefix.clone())));

    let name = "solidcraft-9.9.9-linux-x86_64.tar.gz";
    let payload = gzip_tar(&[
        ("solidcraft-9.9.9-linux-x86_64/bin/solidcraft", b"new version"),
        ("solidcraft-9.9.9-linux-x86_64/bin/solidcraft-cli", b"new cli"),
        ("solidcraft-9.9.9-linux-x86_64/share/doc/solidcraft/README.md", b"notes"),
    ]);
    let release = release_with(&[(name, payload.len()), (SUMS, 100)]);
    let method = Method::Tarball(prefix.clone());

    let wrong = format!("{}  {name}\n", hex(b"something else"));
    let bad = net(vec![(name.into(), payload.clone()), (SUMS.into(), wrong.into_bytes())]);
    let err = run(&release, &InstallKind::LinuxTarball, &method, "x86_64", &bad, &dir.join("staging"), &Progress::default()).unwrap_err();
    assert!(err.contains("doesn't match"), "{err}");
    assert_eq!(std::fs::read(&exe).unwrap(), b"old version", "a bad checksum leaves the install");
    assert!(!dir.join("solidcraft-9.9.8.old").exists());

    let sums = format!("{}  {name}\n", hex(&payload));
    let good = net(vec![(name.into(), payload), (SUMS.into(), sums.into_bytes())]);
    let out = run(&release, &InstallKind::LinuxTarball, &method, "x86_64", &good, &dir.join("staging"), &Progress::default()).unwrap();
    assert_eq!(out, Outcome::Restart(exe.clone()));
    assert_eq!(std::fs::read(&exe).unwrap(), b"new version");
    assert_eq!(std::fs::read(prefix.join("bin/solidcraft-cli")).unwrap(), b"new cli");
    assert_eq!(std::fs::read(prefix.join("share/doc/solidcraft/README.md")).unwrap(), b"notes");
    let backup = dir.join("solidcraft-9.9.8.old");
    assert_eq!(std::fs::read(backup.join("bin/solidcraft")).unwrap(), b"old version", "the previous folder is kept until the next start");
    clean_up_after_update(Some(&exe));
    assert!(!backup.exists(), "the next start removes the previous folder");

    let evil = gzip_bytes(&raw_tar(&[("solidcraft-9.9.9-linux-x86_64/../../escaped", b'0', b"bad")]));
    let evil_path = dir.join("evil.tar.gz");
    std::fs::write(&evil_path, &evil).unwrap();
    let err = apply(&Method::Tarball(prefix.clone()), &evil_path).unwrap_err();
    assert!(err.contains("unsafe"), "{err}");
    assert!(!dir.join("escaped").exists());
    assert!(!dir.join("solidcraft-9.9.8.update-new").exists());
    assert_eq!(std::fs::read(&exe).unwrap(), b"new version");

    let empty = gzip_tar(&[("solidcraft-9.9.9-linux-x86_64/README.md", b"only notes")]);
    let empty_path = dir.join("empty.tar.gz");
    std::fs::write(&empty_path, &empty).unwrap();
    assert!(apply(&Method::Tarball(prefix.clone()), &empty_path).unwrap_err().contains("no solidcraft program"));
    assert_eq!(std::fs::read(&exe).unwrap(), b"new version");
    assert!(!dir.join("solidcraft-9.9.8.update-new").exists());

    let mut raw = Vec::new();
    {
        let mut builder = tar::Builder::new(&mut raw);
        let mut header = tar::Header::new_gnu();
        header.set_path("solidcraft-9.9.9-linux-x86_64/bin/solidcraft").unwrap();
        header.set_entry_type(tar::EntryType::Symlink);
        header.set_size(0);
        header.set_link_name("elsewhere").unwrap();
        header.set_cksum();
        builder.append(&header, std::io::empty()).unwrap();
        builder.finish().unwrap();
    }
    let link_path = dir.join("link.tar.gz");
    std::fs::write(&link_path, gzip_bytes(&raw)).unwrap();
    let err = apply(&Method::Tarball(prefix.clone()), &link_path).unwrap_err();
    assert!(err.contains("refusing"), "{err}");
    assert_eq!(std::fs::read(&exe).unwrap(), b"new version", "a symlink archive does not replace the program");
    assert!(!dir.join("solidcraft-9.9.8.update-new").exists());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_unpacked_release_tree_can_be_replaced() {
    let dir = scratch("release-tree");
    let prefix = dir.join("solidcraft-1.2.3-linux-x86_64");
    write_release_tree(&prefix, b"old version");
    let exe = prefix.join("bin/solidcraft");
    assert_eq!(method(&InstallKind::LinuxTarball, Some(&exe)), Some(Method::Tarball(prefix.clone())));

    let archive = dir.join("new.tar.gz");
    std::fs::write(&archive, gzip_tar(&[("solidcraft-9.9.9-linux-aarch64/bin/solidcraft", b"new version")])).unwrap();
    let out = apply(&Method::Tarball(prefix.clone()), &archive).unwrap();
    assert_eq!(out, Outcome::Restart(exe.clone()));
    assert_eq!(std::fs::read(&exe).unwrap(), b"new version");
    assert_eq!(std::fs::read(dir.join("solidcraft-1.2.3-linux-x86_64.old/bin/solidcraft")).unwrap(), b"old version");
    assert!(dir.join("solidcraft-1.2.3-linux-x86_64.old/share/doc/solidcraft/README.md").is_file());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_release_folder_with_other_files_is_not_replaced() {
    let dir = scratch("extra-files");
    let prefix = dir.join("solidcraft-1.2.3-linux-x86_64");
    let exe = prefix.join("bin/solidcraft");
    write_rel(&prefix, "bin/solidcraft", b"old");
    write_rel(&prefix, "my-drawing.sc", b"mine");
    let archive = dir.join("new.tar.gz");
    std::fs::write(&archive, gzip_tar(&[("solidcraft-9.9.9-linux-x86_64/bin/solidcraft", b"new")])).unwrap();
    assert_eq!(method(&InstallKind::LinuxTarball, Some(&exe)), None, "Update now stays Download");
    let err = apply(&Method::Tarball(prefix.clone()), &archive).unwrap_err();
    assert!(err.contains("not an unpacked release"), "{err}");
    assert_eq!(std::fs::read(&exe).unwrap(), b"old");
    assert_eq!(std::fs::read(prefix.join("my-drawing.sc")).unwrap(), b"mine");
    assert!(!dir.join("solidcraft-1.2.3-linux-x86_64.old").exists());
    assert!(!dir.join("solidcraft-1.2.3-linux-x86_64.update-new").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A copied `~/.local/bin/solidcraft` must not make Update now rename `~/.local`.
#[test]
fn a_copied_local_bin_is_not_replaced() {
    let dir = scratch("local-bin");
    let archive = dir.join("new.tar.gz");
    std::fs::write(&archive, gzip_tar(&[("solidcraft-9.9.9-linux-x86_64/bin/solidcraft", b"new")])).unwrap();

    // Only the copied program. The folder still must not be treated as a release: its name is `.local`.
    let local = dir.join(".local");
    let exe = local.join("bin/solidcraft");
    write_rel(&local, "bin/solidcraft", b"installed");
    write_rel(&local, "bin/solidcraft-cli", b"cli");
    let local_old = dir.join(".local.old");
    write_rel(&local_old, "bin/solidcraft", b"previous");
    write_rel(&local_old, "share/keep.txt", b"keep");

    assert_eq!(method(&InstallKind::LinuxTarball, Some(&exe)), None);
    let err = apply(&Method::Tarball(local.clone()), &archive).unwrap_err();
    assert!(err.contains("not an unpacked release"), "{err}");
    assert_eq!(std::fs::read(&exe).unwrap(), b"installed");
    assert_eq!(std::fs::read(local.join("bin/solidcraft-cli")).unwrap(), b"cli");
    assert!(!dir.join(".local.update-new").exists(), "nothing was staged");
    assert_eq!(std::fs::read(local_old.join("bin/solidcraft")).unwrap(), b"previous", "nothing was renamed over .old");
    clean_up_after_update(Some(&exe));
    assert_eq!(std::fs::read(&exe).unwrap(), b"installed");
    assert_eq!(std::fs::read(local_old.join("share/keep.txt")).unwrap(), b"keep", "the next start does not delete .local.old");

    // The same copy sitting in a `.local` that already holds other programs and files.
    let busy = dir.join("home").join(".local");
    let busy_exe = busy.join("bin/solidcraft");
    write_rel(&busy, "bin/solidcraft", b"installed");
    write_rel(&busy, "bin/other-tool", b"other");
    write_rel(&busy, "share/notes.txt", b"notes");
    assert_eq!(method(&InstallKind::LinuxTarball, Some(&busy_exe)), None);
    assert!(apply(&Method::Tarball(busy.clone()), &archive).is_err());
    assert_eq!(std::fs::read(&busy_exe).unwrap(), b"installed");
    assert_eq!(std::fs::read(busy.join("bin/other-tool")).unwrap(), b"other");
    assert_eq!(std::fs::read(busy.join("share/notes.txt")).unwrap(), b"notes");
    assert!(!dir.join("home").join(".local.old").exists());
    assert!(!dir.join("home").join(".local.update-new").exists());
    clean_up_after_update(Some(&busy_exe));
    assert!(busy.join("share/notes.txt").is_file());

    let _ = std::fs::remove_dir_all(&dir);
}

/// A `solidcraft` binary dropped into a folder that already has other files.
#[test]
fn a_loose_binary_in_a_busy_folder_is_not_replaced() {
    let dir = scratch("busy-folder");
    let busy = dir.join("Downloads");
    let exe = busy.join("solidcraft");
    std::fs::create_dir_all(&busy).unwrap();
    std::fs::write(&exe, b"loose").unwrap();
    std::fs::write(busy.join("photo.jpg"), b"jpeg").unwrap();
    std::fs::write(busy.join("notes.txt"), b"notes").unwrap();
    let busy_old = dir.join("Downloads.old");
    std::fs::create_dir_all(&busy_old).unwrap();
    std::fs::write(busy_old.join("keep.txt"), b"keep").unwrap();
    let archive = dir.join("new.tar.gz");
    std::fs::write(&archive, gzip_tar(&[("solidcraft-9.9.9-linux-x86_64/bin/solidcraft", b"new")])).unwrap();

    assert_eq!(method(&InstallKind::LinuxTarball, Some(&exe)), None);
    let err = apply(&Method::Tarball(busy.clone()), &archive).unwrap_err();
    assert!(err.contains("not an unpacked release"), "{err}");
    assert_eq!(std::fs::read(&exe).unwrap(), b"loose");
    assert_eq!(std::fs::read(busy.join("photo.jpg")).unwrap(), b"jpeg");
    assert_eq!(std::fs::read(busy.join("notes.txt")).unwrap(), b"notes");
    assert!(!dir.join("Downloads.update-new").exists());
    assert_eq!(std::fs::read(busy_old.join("keep.txt")).unwrap(), b"keep", "nothing was renamed");
    clean_up_after_update(Some(&exe));
    assert_eq!(std::fs::read(&exe).unwrap(), b"loose");
    assert_eq!(std::fs::read(busy.join("photo.jpg")).unwrap(), b"jpeg");
    assert_eq!(std::fs::read(busy_old.join("keep.txt")).unwrap(), b"keep", "the next start does not delete the folder");

    let _ = std::fs::remove_dir_all(&dir);
}
