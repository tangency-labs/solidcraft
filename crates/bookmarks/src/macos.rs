//! The system's security-scoped bookmarks: NSURL's bookmark API (Mac App Store build only).
#![allow(unsafe_code)]

use std::path::{Path, PathBuf};

use objc2::rc::Retained;
use objc2::runtime::Bool;
use objc2_foundation::{NSData, NSString, NSURL, NSURLBookmarkCreationOptions, NSURLBookmarkResolutionOptions};

use crate::{Backend, Started};

pub(crate) struct System;

/// A URL whose security-scoped access is on; dropping it turns the access off.
struct Scoped(Retained<NSURL>);

// SAFETY: NSURL is immutable and documented thread-safe by Apple; Scoped only keeps it to stop
// its access when dropped, which may happen on any thread.
unsafe impl Send for Scoped {}

impl Drop for Scoped {
    fn drop(&mut self) {
        // SAFETY: balances the successful startAccessingSecurityScopedResource in `start`.
        unsafe { self.0.stopAccessingSecurityScopedResource() }
    }
}

impl Backend for System {
    fn create(&self, path: &Path) -> Option<Vec<u8>> {
        let url = NSURL::fileURLWithPath(&NSString::from_str(path.to_str()?));
        let data = url
            .bookmarkDataWithOptions_includingResourceValuesForKeys_relativeToURL_error(NSURLBookmarkCreationOptions::WithSecurityScope, None, None)
            .ok()?;
        Some(data.to_vec())
    }

    fn start(&self, bookmark: &[u8]) -> Option<Started> {
        let data = NSData::with_bytes(bookmark);
        let mut stale = Bool::NO;
        let options = NSURLBookmarkResolutionOptions::WithSecurityScope | NSURLBookmarkResolutionOptions::WithoutUI;
        // SAFETY: `stale` is a valid pointer for the duration of the call.
        let url =
            unsafe { NSURL::URLByResolvingBookmarkData_options_relativeToURL_bookmarkDataIsStale_error(&data, options, None, &mut stale) }.ok()?;
        // SAFETY: a plain message to a file URL resolved just above; Scoped stops it again.
        if !unsafe { url.startAccessingSecurityScopedResource() } {
            return None;
        }
        let path = url.path().map(|p| PathBuf::from(p.to_string()));
        let access = Scoped(url);
        Some(Started { path: path?, stale: stale.as_bool(), access: Box::new(access) })
    }
}
