//! Backend-neutral frame publication policy for interactive rendering.

/// Revisions come from the authoritative CAD snapshot and camera state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Revision {
    pub scene: u64,
    pub camera: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Ticket {
    revision: Revision,
    serial: u64,
}

struct Displayed<T> {
    revision: Revision,
    image: T,
}

pub struct LiveFrames<T> {
    revision: Revision,
    next_serial: u64,
    pending: Option<Ticket>,
    displayed: Option<Displayed<T>>,
    paused: bool,
}

impl<T> LiveFrames<T> {
    pub fn new(revision: Revision) -> Self {
        Self {
            revision,
            next_serial: 0,
            pending: None,
            displayed: None,
            paused: false,
        }
    }

    /// Any scene/camera change invalidates pending GPU callbacks. While paused
    /// preserve the last completed image until the user resumes.
    pub fn set_revision(&mut self, revision: Revision) {
        if self.revision != revision {
            self.revision = revision;
            self.pending = None;
            if !self.paused {
                self.displayed = None;
            }
        }
    }

    pub fn set_paused(&mut self, paused: bool) {
        if self.paused == paused {
            return;
        }
        self.paused = paused;
        self.pending = None;
        if !paused
            && self
                .displayed
                .as_ref()
                .is_some_and(|f| f.revision != self.revision)
        {
            self.displayed = None;
        }
    }

    /// A retry on unchanged geometry still replaces the earlier job. No job
    /// is issued while paused or after the serial space is exhausted.
    pub fn begin(&mut self) -> Option<Ticket> {
        if self.paused {
            return None;
        }
        self.next_serial = self.next_serial.checked_add(1)?;
        let ticket = Ticket {
            revision: self.revision,
            serial: self.next_serial,
        };
        self.pending = Some(ticket);
        Some(ticket)
    }

    /// Returns ownership of late/cancelled images to the caller for safe disposal.
    pub fn complete(&mut self, ticket: Ticket, image: T) -> Result<(), T> {
        if self.paused || self.pending != Some(ticket) || self.revision != ticket.revision {
            return Err(image);
        }
        self.pending = None;
        self.displayed = Some(Displayed {
            revision: ticket.revision,
            image,
        });
        Ok(())
    }

    pub fn fail(&mut self, ticket: Ticket) {
        if self.pending == Some(ticket) {
            self.pending = None;
        }
    }

    pub fn displayed(&self) -> Option<&T> {
        self.displayed.as_ref().map(|f| &f.image)
    }

    pub fn revision(&self) -> Revision {
        self.revision
    }
    pub fn is_paused(&self) -> bool {
        self.paused
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rev(scene: u64, camera: u64) -> Revision {
        Revision { scene, camera }
    }

    #[test]
    fn old_camera_and_old_scene_frames_never_take_over() {
        let mut live = LiveFrames::new(rev(1, 1));
        let old = live.begin().unwrap();
        live.set_revision(rev(1, 2));
        let camera = live.begin().unwrap();
        live.set_revision(rev(2, 2));
        let new = live.begin().unwrap();
        assert_eq!(live.complete(new, "new"), Ok(()));
        assert_eq!(live.complete(camera, "camera"), Err("camera"));
        assert_eq!(live.complete(old, "old"), Err("old"));
        assert_eq!(live.displayed(), Some(&"new"));
    }
    #[test]
    fn pause_freezes_and_resume_drops_stale_image() {
        let mut live = LiveFrames::new(rev(1, 1));
        let first = live.begin().unwrap();
        live.complete(first, 1).unwrap();
        let pending = live.begin().unwrap();
        live.set_paused(true);
        live.set_revision(rev(2, 2));
        assert!(live.is_paused());
        assert_eq!(live.displayed(), Some(&1));
        assert!(live.begin().is_none());
        assert_eq!(live.complete(pending, 2), Err(2));
        live.set_paused(false);
        assert!(live.displayed().is_none());
        assert_eq!(live.revision(), rev(2, 2));
        let next = live.begin().unwrap();
        live.complete(next, 3).unwrap();
        assert_eq!(live.displayed(), Some(&3));
    }
    #[test]
    fn same_revision_retry_rejects_late_failure_and_success() {
        let mut live = LiveFrames::new(rev(1, 1));
        let previous = live.begin().unwrap();
        let next = live.begin().unwrap();
        live.fail(previous);
        assert_eq!(live.complete(previous, 1), Err(1));
        assert_eq!(live.complete(next, 2), Ok(()));
        assert_eq!(live.complete(next, 3), Err(3));
        assert_eq!(live.displayed(), Some(&2));
    }
    #[test]
    fn an_ordinary_live_edit_hides_the_old_preview_immediately() {
        let mut live = LiveFrames::new(rev(1, 1));
        let first = live.begin().unwrap();
        live.complete(first, 1).unwrap();
        live.set_revision(rev(1, 2));
        assert!(live.displayed().is_none());
        let next = live.begin().unwrap();
        live.fail(next);
        assert!(live.displayed().is_none());
    }
    #[test]
    fn pause_without_changes_can_keep_same_revision_after_resume() {
        let mut live = LiveFrames::new(rev(1, 1));
        let first = live.begin().unwrap();
        live.complete(first, 1).unwrap();
        live.set_paused(true);
        live.set_paused(false);
        assert_eq!(live.displayed(), Some(&1));
    }
}
