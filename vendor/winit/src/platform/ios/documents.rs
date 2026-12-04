//! Main-thread UIKit document import/export and activity sheets.
//!
//! Import uses `asCopy`, then coordinates a bounded copy into host-owned storage on a worker.
//! Export uses `asCopy` too: UIKit owns provider coordination and the completion acknowledgement.
//! No security-scoped provider path escapes this module or is kept as a writable document path.

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::task::{Context, Poll, Waker};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{Bool, ProtocolObject};
use objc2::{declare_class, msg_send_id, mutability, ClassType, DeclaredClass};
use objc2_foundation::{
    MainThreadMarker, NSArray, NSError, NSFileCoordinator, NSFileCoordinatorReadingOptions,
    NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString, NSURL,
};
use objc2_ui_kit::{
    UIActivityType, UIActivityViewController, UIAdaptivePresentationControllerDelegate,
    UIApplication, UIDocumentPickerDelegate, UIDocumentPickerViewController,
    UIPresentationController, UIViewController, UIWindowScene,
};
use objc2_uniform_type_identifiers::UTType;

/// A selected imported local path, successful export/share (`Some`), or user cancellation (`None`).
pub type Outcome = Result<Option<PathBuf>, String>;

// Until the host actually polls a successful import, the result owns its fresh directory.
// Dropping the picker before or after worker completion must not leak an unclaimed copy.
struct Delivery {
    result: Outcome,
    imported: bool,
}

impl Delivery {
    fn take(mut self) -> Outcome {
        std::mem::replace(&mut self.result, Ok(None))
    }
}

impl Drop for Delivery {
    fn drop(&mut self) {
        if self.imported {
            if let Ok(Some(path)) = &self.result {
                // Only copy_import's exclusively created directory is owned by this delivery.
                if let Some(directory) = path.parent() {
                    let _ = std::fs::remove_dir_all(directory);
                }
            }
        }
    }
}

#[derive(Clone)]
struct Completion {
    sender: mpsc::Sender<Delivery>,
    waker: Arc<Mutex<Option<Waker>>>,
    finished: Arc<AtomicBool>,
}

impl Completion {
    fn send(&self, result: Outcome) {
        self.deliver(Delivery {
            result,
            imported: false,
        });
    }

    fn deliver(&self, result: Delivery) {
        if !self.finished.swap(true, Ordering::AcqRel) {
            let _ = self.sender.send(result);
            let waker = self.waker.lock().ok().and_then(|mut slot| slot.take());
            if let Some(waker) = waker {
                waker.wake();
            }
        }
    }
}

struct DelegateState {
    complete: Completion,
    selected: Cell<bool>,
    import_directory: Option<PathBuf>,
    exported: Option<PathBuf>,
}

declare_class!(
    struct DocumentDelegate;
    unsafe impl ClassType for DocumentDelegate {
        type Super = NSObject;
        type Mutability = mutability::MainThreadOnly;
        const NAME: &'static str = "SolidCraftDocumentPickerDelegate";
    }
    impl DeclaredClass for DocumentDelegate { type Ivars = DelegateState; }
    unsafe impl NSObjectProtocol for DocumentDelegate {}
    unsafe impl UIDocumentPickerDelegate for DocumentDelegate {
        #[method(documentPicker:didPickDocumentsAtURLs:)]
        fn selected(&self, _picker: &UIDocumentPickerViewController, urls: &NSArray<NSURL>) {
            let state = self.ivars();
            state.selected.set(true);
            let Some(url) = urls.first_retained() else {
                state.complete.send(Ok(None));
                return;
            };
            if let Some(directory) = state.import_directory.clone() {
                let complete = state.complete.clone();
                let fallback = complete.clone();
                let worker = std::thread::Builder::new().name("iPad document import".into()).spawn(move || {
                    let result = objc2::rc::autoreleasepool(|_| coordinated_import(&url, &directory, &complete.finished)).map(Some);
                    complete.deliver(Delivery { result, imported: true });
                });
                if let Err(error) = worker {
                    fallback.send(Err(format!("Could not start document import: {error}")));
                }
            } else {
                // This callback acknowledges the provider's completed copy, not just a path choice.
                state.complete.send(Ok(state.exported.clone()));
            }
        }

        #[method(documentPickerWasCancelled:)]
        fn cancelled(&self, _picker: &UIDocumentPickerViewController) {
            self.ivars().complete.send(Ok(None));
        }
    }
    unsafe impl UIAdaptivePresentationControllerDelegate for DocumentDelegate {
        #[method(presentationControllerDidDismiss:)]
        fn dismissed(&self, _presentation: &UIPresentationController) {
            // Selection can dismiss the picker before its coordinated worker copy ends.
            if !self.ivars().selected.get() {
                self.ivars().complete.send(Ok(None));
            }
        }
    }
);

/// A UIKit sheet and its asynchronous result. Dropping it dismisses/cancels the request.
/// UIKit references make this value main-thread-only; imports perform file work on a worker.
pub struct Request {
    controller: Retained<UIViewController>,
    _delegate: Retained<DocumentDelegate>,
    receiver: mpsc::Receiver<Delivery>,
    completion: Completion,
}

impl Future for Request {
    type Output = Outcome;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        if let Ok(mut waker) = self.completion.waker.lock() {
            *waker = Some(cx.waker().clone());
        }
        match self.receiver.try_recv() {
            Ok(result) => Poll::Ready(result.take()),
            Err(mpsc::TryRecvError::Disconnected) => {
                Poll::Ready(Err("Document request stopped".into()))
            }
            Err(mpsc::TryRecvError::Empty) => Poll::Pending,
        }
    }
}

impl Drop for Request {
    fn drop(&mut self) {
        self.completion.finished.store(true, Ordering::Release);
        // SAFETY: Request owns main-thread-only UIKit objects. Cancel without delivering a fake
        // successful file; UIKit's delegate is weak and retained until this request is dropped.
        unsafe {
            self.controller
                .dismissViewControllerAnimated_completion(true, None)
        };
    }
}

fn presenter(mtm: MainThreadMarker, scene_id: &str) -> Result<Retained<UIViewController>, String> {
    // SAFETY: Query only this process's foreground UIKit scenes on the main thread.
    for scene in unsafe { UIApplication::sharedApplication(mtm).connectedScenes() }.iter() {
        if !scene.is_kind_of::<UIWindowScene>() {
            continue;
        }
        let scene = unsafe { &*(scene as *const _ as *const UIWindowScene) };
        if unsafe { scene.session().persistentIdentifier() }.to_string() != scene_id {
            continue;
        }
        for window in unsafe { scene.windows() }.iter() {
            if window.isKeyWindow() {
                if let Some(root) = window.rootViewController() {
                    if unsafe { root.presentedViewController() }.is_some() {
                        return Err("Another system sheet is already open".into());
                    }
                    return Ok(root);
                }
            }
        }
    }
    Err("No active iPad window is available".into())
}

fn state(
    mtm: MainThreadMarker,
    import_directory: Option<PathBuf>,
    exported: Option<PathBuf>,
) -> (
    Retained<DocumentDelegate>,
    Completion,
    mpsc::Receiver<Delivery>,
) {
    let (sender, receiver) = mpsc::channel();
    let complete = Completion {
        sender,
        waker: Arc::new(Mutex::new(None)),
        finished: Arc::new(AtomicBool::new(false)),
    };
    let allocated = mtm.alloc().set_ivars(DelegateState {
        complete: complete.clone(),
        selected: Cell::new(false),
        import_directory,
        exported,
    });
    // SAFETY: NSObject initialization follows declared-class allocation with initialized ivars.
    let delegate = unsafe { msg_send_id![super(allocated), init] };
    (delegate, complete, receiver)
}

fn present(
    root: &UIViewController,
    controller: &UIViewController,
    delegate: &DocumentDelegate,
) -> Result<(), String> {
    // SAFETY: All objects are live and main-thread-only. iPad activity sheets require a popover
    // source; use the presenting view's centre instead of retaining a stale Rust widget rectangle.
    unsafe {
        if let Some(popover) = controller.popoverPresentationController() {
            let view = root
                .view()
                .ok_or("The presenting iPad view is unavailable")?;
            let bounds = view.bounds();
            popover.setSourceView(Some(&view));
            popover.setSourceRect(NSRect::new(
                NSPoint::new(
                    bounds.origin.x + bounds.size.width / 2.0,
                    bounds.origin.y + bounds.size.height / 2.0,
                ),
                NSSize::new(1.0, 1.0),
            ));
        }
        if let Some(presentation) = controller.presentationController() {
            presentation.setDelegate(Some(ProtocolObject::from_ref(delegate)));
        }
        root.presentViewController_animated_completion(controller, true, None);
    }
    Ok(())
}

/// Import one document through Files (including providers) into a stable, private local copy.
pub fn import(scene_id: &str, extensions: &[&str], directory: &Path) -> Result<Request, String> {
    let mtm = MainThreadMarker::new().ok_or("Document picker requires the UIKit main thread")?;
    let root = presenter(mtm, scene_id)?;
    let mut types = Vec::new();
    for extension in extensions.iter().take(64) {
        if !extension.is_empty()
            && extension.len() <= 32
            && extension.bytes().all(|b| b.is_ascii_alphanumeric())
        {
            if let Some(kind) =
                unsafe { UTType::typeWithFilenameExtension(&NSString::from_str(extension)) }
            {
                types.push(kind);
            }
        }
    }
    if types.is_empty() {
        types.push(
            unsafe { UTType::typeWithIdentifier(&NSString::from_str("public.data")) }
                .ok_or("File types are unavailable")?,
        );
    }
    let (delegate, completion, receiver) = state(mtm, Some(directory.to_path_buf()), None);
    // SAFETY: Types are live UTType objects, UIKit copies selected provider files into the sandbox.
    let picker = unsafe {
        UIDocumentPickerViewController::initForOpeningContentTypes_asCopy(
            mtm.alloc(),
            &NSArray::from_vec(types),
            true,
        )
    };
    unsafe {
        picker.setAllowsMultipleSelection(false);
        picker.setShouldShowFileExtensions(true);
        picker.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    }
    present(&root, &picker, &delegate)?;
    Ok(Request {
        controller: Retained::into_super(picker),
        _delegate: delegate,
        receiver,
        completion,
    })
}

fn local_url(path: &Path) -> Result<Retained<NSURL>, String> {
    if !path.is_absolute()
        || !std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file() || m.is_dir())
    {
        return Err("A completed local file is required".into());
    }
    let path = path.to_str().ok_or("File path is not valid Unicode")?;
    // SAFETY: Foundation creates and retains a file URL from this owned string.
    Ok(unsafe { NSURL::fileURLWithPath(&NSString::from_str(path)) })
}

/// Export an already fully written local file. Cancellation leaves its local copy untouched.
pub fn export(scene_id: &str, paths: &[PathBuf]) -> Result<Request, String> {
    if paths.is_empty() || paths.len() > 512 {
        return Err("Export requires 1–512 local files or folders".into());
    }
    let path = &paths[0];
    let mtm = MainThreadMarker::new().ok_or("Document picker requires the UIKit main thread")?;
    let root = presenter(mtm, scene_id)?;
    let urls = paths
        .iter()
        .map(|path| local_url(path))
        .collect::<Result<Vec<_>, _>>()?;
    let (delegate, completion, receiver) = state(mtm, None, Some(path.to_path_buf()));
    let picker = unsafe {
        UIDocumentPickerViewController::initForExportingURLs_asCopy(
            mtm.alloc(),
            &NSArray::from_vec(urls),
            true,
        )
    };
    unsafe { picker.setDelegate(Some(ProtocolObject::from_ref(&*delegate))) };
    present(&root, &picker, &delegate)?;
    Ok(Request {
        controller: Retained::into_super(picker),
        _delegate: delegate,
        receiver,
        completion,
    })
}

/// Share a fully written file using UIKit. Only a completed activity acknowledges success.
pub fn share(scene_id: &str, path: &Path) -> Result<Request, String> {
    let mtm = MainThreadMarker::new().ok_or("Share sheet requires the UIKit main thread")?;
    let root = presenter(mtm, scene_id)?;
    let url = local_url(path)?;
    let (delegate, completion, receiver) = state(mtm, None, Some(path.to_path_buf()));
    // SAFETY: NSArray erases its generic type at runtime; every retained NSURL is an object.
    let items: Retained<NSArray> = unsafe { Retained::cast(NSArray::from_slice(&[&*url])) };
    let sheet = unsafe {
        UIActivityViewController::initWithActivityItems_applicationActivities(
            mtm.alloc(),
            &items,
            None,
        )
    };
    let finished = completion.clone();
    let path = path.to_path_buf();
    let block = RcBlock::new(
        move |_activity: *mut UIActivityType,
              completed: Bool,
              _items: *mut NSArray,
              error: *mut NSError| {
            let result = if let Some(error) = unsafe { error.as_ref() } {
                Err(error.to_string())
            } else {
                Ok(completed.as_bool().then(|| path.clone()))
            };
            finished.send(result);
        },
    );
    unsafe { sheet.setCompletionWithItemsHandler((&*block as *const _) as *mut _) };
    present(&root, &sheet, &delegate)?;
    Ok(Request {
        controller: Retained::into_super(sheet),
        _delegate: delegate,
        receiver,
        completion,
    })
}

fn coordinated_import(
    url: &NSURL,
    directory: &Path,
    cancelled: &AtomicBool,
) -> Result<PathBuf, String> {
    // SAFETY: NSURL is Send/Sync. This worker alone balances its scope, and performs all reads
    // inside NSFileCoordinator's accessor. asCopy URLs are normally already sandbox-local.
    let scoped = unsafe { url.startAccessingSecurityScopedResource() };
    let result = RefCell::new(Err(
        "The file provider did not supply the document".to_string()
    ));
    let accessor = RcBlock::new(|coordinated: NonNull<NSURL>| {
        let url = unsafe { coordinated.as_ref() };
        let path = if unsafe { url.isFileURL() } {
            unsafe { url.path() }.map(|p| PathBuf::from(p.to_string()))
        } else {
            None
        };
        *result.borrow_mut() = path
            .ok_or_else(|| "The provider did not return a local file".into())
            .and_then(|path| copy_import(&path, directory, cancelled));
    });
    let coordinator = unsafe { NSFileCoordinator::new() };
    let mut error = None;
    unsafe {
        coordinator.coordinateReadingItemAtURL_options_error_byAccessor(
            url,
            NSFileCoordinatorReadingOptions::empty(),
            Some(&mut error),
            &accessor,
        )
    };
    if scoped {
        unsafe { url.stopAccessingSecurityScopedResource() };
    }
    drop(accessor);
    if let Some(error) = error {
        return Err(error.to_string());
    }
    result.into_inner()
}

fn copy_import(source: &Path, directory: &Path, cancelled: &AtomicBool) -> Result<PathBuf, String> {
    use std::io::{Read as _, Write as _};
    use std::os::unix::fs::OpenOptionsExt as _;
    const LIMIT: u64 = 1024 * 1024 * 1024;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let metadata = std::fs::symlink_metadata(source).map_err(|e| e.to_string())?;
    if !metadata.is_file() || metadata.len() > LIMIT {
        return Err("The selected file is not a regular file or exceeds 1 GiB".into());
    }
    let name = source
        .file_name()
        .filter(|n| !n.is_empty())
        .ok_or("The selected file has no name")?;
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    std::fs::create_dir_all(directory).map_err(|e| e.to_string())?;
    let owned = directory.join(format!(
        "Import-{nonce}-{}",
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&owned).map_err(|e| e.to_string())?;
    let path = owned.join(name);
    let temporary = owned.join(".importing");
    let result = (|| {
        // A provider can change an entry between metadata and open. Refuse symlinks at open,
        // and avoid blocking on a substituted FIFO before checking the opened file itself.
        let mut reader = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(source)
            .map_err(|e| e.to_string())?;
        let opened = reader.metadata().map_err(|e| e.to_string())?;
        if !opened.is_file() || opened.len() > LIMIT {
            return Err("The selected file changed or exceeds 1 GiB".into());
        }
        let mut writer = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(|e| e.to_string())?;
        let mut bytes = vec![0_u8; 1024 * 1024];
        let mut total = 0_u64;
        loop {
            if cancelled.load(Ordering::Acquire) {
                return Err("Import cancelled".into());
            }
            let read = reader.read(&mut bytes).map_err(|e| e.to_string())?;
            if read == 0 {
                break;
            }
            total += read as u64;
            if total > LIMIT {
                return Err("The selected file exceeds 1 GiB".into());
            }
            writer
                .write_all(&bytes[..read])
                .map_err(|e| e.to_string())?;
        }
        writer.sync_all().map_err(|e| e.to_string())?;
        std::fs::rename(&temporary, &path).map_err(|e| e.to_string())?;
        Ok(path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&owned);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelled_import_delivery_cleans_only_unclaimed_copies() {
        let root = std::env::temp_dir().join(format!(
            "winit-delivery-{}-{}",
            std::process::id(),
            NEXT_TEST.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&root).unwrap();
        let source = root.join("Original.sc");
        std::fs::write(&source, b"complete document").unwrap();
        for cancel_before_send in [false, true] {
            let copied =
                copy_import(&source, &root.join("working"), &AtomicBool::new(false)).unwrap();
            let (sender, receiver) = mpsc::channel();
            let completion = Completion {
                sender,
                waker: Arc::new(Mutex::new(None)),
                finished: Arc::new(AtomicBool::new(cancel_before_send)),
            };
            completion.deliver(Delivery {
                result: Ok(Some(copied.clone())),
                imported: true,
            });
            drop(receiver);
            assert!(
                !copied.parent().unwrap().exists(),
                "cancel before send: {cancel_before_send}"
            );
            assert_eq!(std::fs::read(&source).unwrap(), b"complete document");
        }
        let copied = copy_import(&source, &root.join("working"), &AtomicBool::new(false)).unwrap();
        let delivered = Delivery {
            result: Ok(Some(copied.clone())),
            imported: true,
        }
        .take();
        assert_eq!(delivered.unwrap(), Some(copied.clone()));
        assert!(copied.exists(), "a polled import belongs to the host");
        drop(Delivery {
            result: Ok(Some(source.clone())),
            imported: false,
        });
        assert!(source.exists(), "export/share never own their source file");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn imports_keep_existing_files_and_cancel_without_partial_results() {
        let root = std::env::temp_dir().join(format!(
            "winit-import-{}-{}",
            std::process::id(),
            NEXT_TEST.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&root).unwrap();
        let source = root.join("Part.sc");
        std::fs::write(&source, b"complete document").unwrap();
        let copied =
            copy_import(&source, &root.join("documents"), &AtomicBool::new(false)).unwrap();
        assert_ne!(copied, source);
        assert_eq!(std::fs::read(copied).unwrap(), b"complete document");
        assert!(copy_import(&source, &root.join("cancelled"), &AtomicBool::new(true)).is_err());
        assert_eq!(
            std::fs::read_dir(root.join("cancelled")).unwrap().count(),
            0
        );
        assert_eq!(std::fs::read(source).unwrap(), b"complete document");
        std::fs::remove_dir_all(root).unwrap();
    }

    static NEXT_TEST: AtomicU64 = AtomicU64::new(0);
}
