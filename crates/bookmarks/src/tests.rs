use super::*;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Bookmarks as the system would make them: a bookmark names its path, and the paths this test
/// moved resolve to their new place.
#[derive(Default)]
struct Fake {
    moved: Mutex<BTreeMap<PathBuf, PathBuf>>,
    stale: Mutex<Vec<PathBuf>>,
    unreachable: Mutex<Vec<PathBuf>>,
    created: AtomicUsize,
    stopped: Arc<AtomicUsize>,
}

struct Access(Arc<AtomicUsize>);

impl Drop for Access {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

impl Backend for &Fake {
    fn create(&self, path: &Path) -> Option<Vec<u8>> {
        self.created.fetch_add(1, Ordering::SeqCst);
        Some(path.as_os_str().as_encoded_bytes().to_vec())
    }
    fn start(&self, bookmark: &[u8]) -> Option<Started> {
        let named = PathBuf::from(String::from_utf8(bookmark.to_vec()).ok()?);
        if self.unreachable.lock().ok()?.contains(&named) {
            return None;
        }
        let stale = self.stale.lock().ok()?.contains(&named);
        let path = self.moved.lock().ok()?.get(&named).cloned().unwrap_or(named);
        Some(Started { path, stale, access: Box::new(Access(self.stopped.clone())) })
    }
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn scratch() -> Scratch {
    static N: AtomicUsize = AtomicUsize::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    Scratch(std::env::temp_dir().join(format!("solidcraft-bookmarks-test-{}-{n}", std::process::id())))
}

#[test]
fn a_remembered_file_is_restored_and_a_stranger_is_not() {
    let dir = scratch();
    let fake = Fake::default();
    let store = Store::new(dir.0.clone(), &fake);
    assert!(store.remember(Path::new("/Users/a/Designs/bracket.sc")));
    assert!(store.file(Path::new("/Users/a/Designs/bracket.sc")).is_file(), "kept as one file of raw bytes");
    assert!(store.restore(Path::new("/Users/a/Designs/bracket.sc")));
    assert!(!store.restore(Path::new("/Users/a/Designs/other.sc")), "no bookmark for it or its folders");
}

#[test]
fn a_folder_bookmark_covers_the_files_inside_it() {
    let dir = scratch();
    let fake = Fake::default();
    let store = Store::new(dir.0.clone(), &fake);
    store.remember(Path::new("/Users/a/Designs"));
    assert!(store.restore(Path::new("/Users/a/Designs/arm/link.sc")));
    assert!(store.restore(Path::new("/Users/a/Designs/base.sc")), "the folder's access is already on");
    assert!(!store.restore(Path::new("/Users/a/Other/base.sc")));
}

#[test]
fn a_moved_file_does_not_grant_its_old_path() {
    let dir = scratch();
    let fake = Fake::default();
    let store = Store::new(dir.0.clone(), &fake);
    store.remember(Path::new("/Users/a/old.sc"));
    fake.moved.lock().unwrap().insert("/Users/a/old.sc".into(), "/Users/a/new.sc".into());
    assert!(!store.restore(Path::new("/Users/a/old.sc")));
    assert!(store.restore(Path::new("/Users/a/new.sc")), "its access, started on the way, holds the new place");
}

#[test]
fn a_stale_bookmark_is_made_again_and_one_that_does_not_resolve_is_kept() {
    let dir = scratch();
    let fake = Fake::default();
    let store = Store::new(dir.0.clone(), &fake);
    let path = Path::new("/Volumes/usb/part.sc");
    store.remember(path);
    fake.unreachable.lock().unwrap().push(path.into());
    assert!(!store.restore(path));
    assert!(store.file(path).is_file(), "kept for when the drive is back");
    fake.unreachable.lock().unwrap().clear();
    fake.stale.lock().unwrap().push(path.into());
    let before = fake.created.load(Ordering::SeqCst);
    assert!(store.restore(path));
    assert_eq!(fake.created.load(Ordering::SeqCst), before + 1, "made again while the access is on");
}

#[test]
fn forgetting_stops_the_access_and_drops_the_bookmark() {
    let dir = scratch();
    let fake = Fake::default();
    let path = Path::new("/Users/a/gone.sc");
    {
        let store = Store::new(dir.0.clone(), &fake);
        store.remember(path);
        assert!(store.restore(path));
        store.forget(path);
        assert_eq!(fake.stopped.load(Ordering::SeqCst), 1);
        assert!(!store.file(path).exists());
        assert!(!store.restore(path));
        store.remember(Path::new("/Users/a/kept.sc"));
        assert!(store.restore(Path::new("/Users/a/kept.sc")));
    }
    assert_eq!(fake.stopped.load(Ordering::SeqCst), 2, "the rest stops with the store");
}

#[test]
fn outside_the_store_build_nothing_happens() {
    if ENABLED {
        return;
    }
    // Without init (and init does nothing here), every call is a no-op and access is there.
    init(Some(std::env::temp_dir().join("solidcraft-bookmarks-never")));
    remember(Path::new("/anything"));
    assert!(restore(Path::new("/anything/else")));
    forget(Path::new("/anything"));
    assert!(!std::env::temp_dir().join("solidcraft-bookmarks-never").exists());
}
