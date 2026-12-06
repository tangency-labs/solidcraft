//! Shared filesystem publication for streamed raw EXR qualification examples.
use solidcraft_render::job::CancelToken;
use std::{
    error::Error,
    fs::{self, File},
    io,
    path::Path,
};

// The encoder must finish and sync the file before returning success.
pub(super) fn stage_and_publish(
    out: &Path,
    cancel: &CancelToken,
    encode: impl FnOnce(File) -> Result<(), Box<dyn Error>>,
) -> Result<(), Box<dyn Error>> {
    cancel.check()?;
    let temporary = out.with_extension("incomplete");
    // Reserve ownership before entering the cleanup path. An earlier
    // invocation's staging file must survive a create_new collision.
    let file = File::options()
        .create_new(true)
        .write(true)
        .open(&temporary)?;
    if let Err(cause) = encode(file) {
        return match fs::remove_file(&temporary) {
            Ok(()) => Err(cause),
            Err(cleanup) => Err(format!(
                "{cause}; could not remove stage {}: {cleanup}",
                temporary.display()
            )
            .into()),
        };
    }
    publish_synced_stage(&temporary, out, cancel)?;
    Ok(())
}

// Before the exclusive link the stage is the only name this run owns. If
// cleanup itself fails, report it without hiding the original write/link error.
fn discard_owned_stage(temporary: &Path, cause: io::Error) -> io::Error {
    match fs::remove_file(temporary) {
        Ok(()) => cause,
        Err(cleanup) => io::Error::other(format!(
            "{cause}; could not remove stage {}: {cleanup}",
            temporary.display()
        )),
    }
}

fn publish_synced_stage(temporary: &Path, out: &Path, cancel: &CancelToken) -> io::Result<()> {
    #[cfg(unix)]
    let directory = {
        let parent = out
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        File::open(parent).map_err(|err| discard_owned_stage(temporary, err))?
    };
    // Observe cancellation immediately before the exclusive link. The
    // link is the commit boundary; after it, finish publication and never
    // treat a concurrent cancellation as rolling the complete master back.
    if cancel.is_cancelled() {
        return Err(discard_owned_stage(
            temporary,
            io::Error::new(io::ErrorKind::Interrupted, "EXR publication cancelled"),
        ));
    }
    fs::hard_link(temporary, out).map_err(|err| discard_owned_stage(temporary, err))?;

    #[cfg(unix)]
    let sync_directory = || directory.sync_all();
    // Other platforms preserve the synced file and exclusive link, with
    // no directory-durability claim.
    #[cfg(not(unix))]
    let sync_directory = || Ok(());
    finish_linked_publication(temporary, out, sync_directory)
}

fn finish_linked_publication(
    temporary: &Path,
    out: &Path,
    sync_directory: impl Fn() -> io::Result<()>,
) -> io::Result<()> {
    // The destination now exists and is complete. A subsequent error does
    // not undo it; tell callers to inspect it instead of blindly retrying.
    let published_error = |operation, err| {
        io::Error::other(format!(
            "{} was published as a complete EXR, but {operation} failed: {err}",
            out.display()
        ))
    };
    // Persist the final name before unlinking the staging name.
    sync_directory().map_err(|err| published_error("directory sync (stage retained)", err))?;
    fs::remove_file(temporary).map_err(|err| published_error("stage removal", err))?;
    sync_directory().map_err(|err| published_error("directory sync after stage removal", err))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::Write,
        path::PathBuf,
        time::{SystemTime, UNIX_EPOCH},
    };

    struct OutputDir(PathBuf);

    impl OutputDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "penumbra-exr-publish-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn stage(&self, data: &[u8]) -> PathBuf {
            let path = self.0.join("frame.incomplete");
            let mut file = File::options()
                .create_new(true)
                .write(true)
                .open(&path)
                .unwrap();
            file.write_all(data).unwrap();
            file.sync_all().unwrap();
            path
        }
    }

    impl Drop for OutputDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn synced_publication_preserves_the_complete_file_and_removes_stage() {
        let dir = OutputDir::new();
        let data = b"complete example";
        let stage = dir.stage(data);
        let out = dir.0.join("frame.exr");
        publish_synced_stage(&stage, &out, &CancelToken::default()).unwrap();
        assert_eq!(fs::read(out).unwrap(), data);
        assert!(!stage.exists());
    }

    #[test]
    fn publication_refuses_existing_destination_without_overwriting() {
        let dir = OutputDir::new();
        let stage = dir.stage(b"new");
        let out = dir.0.join("frame.exr");
        fs::write(&out, b"existing").unwrap();
        let error = publish_synced_stage(&stage, &out, &CancelToken::default()).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(out).unwrap(), b"existing");
        assert!(!stage.exists());
    }

    #[test]
    fn pre_link_cancellation_cleans_only_owned_stage_and_does_not_publish() {
        for existing_destination in [false, true] {
            let dir = OutputDir::new();
            let stage = dir.stage(b"finished candidate");
            let out = dir.0.join("frame.exr");
            let unrelated = dir.0.join("other.incomplete");
            fs::write(&unrelated, b"other run").unwrap();
            if existing_destination {
                fs::write(&out, b"previous master").unwrap();
            }

            let cancel = CancelToken::default();
            cancel.cancel();
            let error = publish_synced_stage(&stage, &out, &cancel).unwrap_err();

            assert_eq!(error.kind(), io::ErrorKind::Interrupted);
            assert!(!stage.exists());
            assert_eq!(fs::read(unrelated).unwrap(), b"other run");
            if existing_destination {
                assert_eq!(fs::read(out).unwrap(), b"previous master");
            } else {
                assert!(!out.exists());
            }
        }
    }

    #[test]
    fn cancellation_during_encoding_honors_the_pre_link_check() {
        let dir = OutputDir::new();
        let out = dir.0.join("frame.exr");
        let cancel = CancelToken::default();
        let error = stage_and_publish(&out, &cancel, |mut file| {
            file.write_all(b"complete but cancelled")?;
            file.sync_all()?;
            cancel.cancel();
            Ok(())
        })
        .unwrap_err();
        assert_eq!(
            error.downcast_ref::<io::Error>().unwrap().kind(),
            io::ErrorKind::Interrupted
        );
        assert!(!out.exists());
        assert!(!out.with_extension("incomplete").exists());
    }

    #[test]
    fn partial_encoding_error_never_publishes_and_preserves_other_stage() {
        let dir = OutputDir::new();
        let out = dir.0.join("frame.exr");
        let unrelated = dir.0.join("other.incomplete");
        fs::write(&unrelated, b"other run").unwrap();
        let error = stage_and_publish(&out, &CancelToken::default(), |mut file| {
            file.write_all(b"partial image")?;
            Err(io::Error::other("injected encode error").into())
        })
        .unwrap_err();
        assert_eq!(error.to_string(), "injected encode error");
        assert!(!out.exists());
        assert!(!out.with_extension("incomplete").exists());
        assert_eq!(fs::read(unrelated).unwrap(), b"other run");
    }

    #[test]
    fn directory_sync_failure_is_reported_without_discarding_the_published_file() {
        for failure_call in [1, 2] {
            let dir = OutputDir::new();
            let stage = dir.stage(b"complete");
            let out = dir.0.join("frame.exr");
            fs::hard_link(&stage, &out).unwrap();
            let calls = std::cell::Cell::new(0);
            let error = finish_linked_publication(&stage, &out, || {
                calls.set(calls.get() + 1);
                if calls.get() == failure_call {
                    Err(io::Error::other("injected directory error"))
                } else {
                    Ok(())
                }
            })
            .unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains("was published as a complete EXR")
            );
            assert_eq!(calls.get(), failure_call);
            assert_eq!(stage.exists(), failure_call == 1);
            assert_eq!(fs::read(out).unwrap(), b"complete");
        }
    }
}
