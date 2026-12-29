//! How far the app's long work is, for its icon on the taskbar or dock (#14787): the operations
//! the panel in the view lists ([`crate::operations::current`]) and the picture being rendered.
//! The host draws it ([`crate::Services::taskbar`]); without one, nothing is looked at.
//!
//! It is followed from the app's logic, which also runs while the window is minimized or covered:
//! the icon is of use mostly then.

use crate::SolveApp;

/// What the icon shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Taskbar {
    /// Nothing under way: a plain icon.
    #[default]
    Idle,
    /// Work that doesn't say how far it is.
    Busy,
    /// Work done so far, in per cent (0 to 100).
    Percent(u8),
    /// The app quits: a plain icon, set before the process ends.
    Quitting,
}

/// How long work must have run before the icon shows it (s): short work would only make it flash.
const SHOW_AFTER_S: f64 = 1.0;
/// How often the work is looked at (s).
const LOOK_EVERY_S: f64 = 0.25;

/// What the icon was last told, and the work it follows.
#[derive(Debug, Default)]
pub(crate) struct Follow {
    looked: Option<f64>,
    /// Since when something has been under way.
    since: Option<f64>,
    /// The key of the work shown, so that the bar doesn't jump between several.
    key: Option<String>,
    told: Taskbar,
}

impl Follow {
    /// Take in the work under way at `now` (s): each one's key and how far it is (0 to 1), where
    /// it says. What to tell the icon, when that changed.
    fn step(&mut self, work: &[(String, Option<f32>)], now: f64) -> Option<Taskbar> {
        let shown = work.iter().find(|(key, _)| Some(key) == self.key.as_ref());
        // One that counts before one that doesn't: it says more.
        let shown = shown.filter(|(_, far)| far.is_some()).or_else(|| work.iter().find(|(_, far)| far.is_some())).or(shown).or(work.first());
        self.key = shown.map(|(key, _)| key.clone());
        let next = match shown {
            None => {
                self.since = None;
                Taskbar::Idle
            }
            Some((_, far)) => {
                if now - *self.since.get_or_insert(now) < SHOW_AFTER_S {
                    return None;
                }
                far.map_or(Taskbar::Busy, |far| Taskbar::Percent((far.clamp(0.0, 1.0) * 100.0).floor() as u8))
            }
        };
        (std::mem::replace(&mut self.told, next) != next).then_some(next)
    }
}

/// The work under way now: what runs, not what waits for its turn or for the person.
fn work(app: &SolveApp) -> Vec<(String, Option<f32>)> {
    let rows = crate::operations::current(app).into_iter().filter(|row| !row.queued && !row.waiting);
    let mut work: Vec<_> = rows.map(|row| (row.key.clone(), row.fraction())).collect();
    work.extend(crate::render_workspace::picture_progress(app).map(|far| ("render".to_string(), far)));
    work
}

/// Once a frame, from the app's logic.
pub(crate) fn tick(app: &mut SolveApp, ctx: &egui::Context) {
    if app.services.taskbar.is_none() {
        return;
    }
    let now = ctx.input(|i| i.time);
    if app.taskbar.looked.is_none_or(|looked| now - looked >= LOOK_EVERY_S) {
        app.taskbar.looked = Some(now);
        let work = work(app);
        if let Some(next) = app.taskbar.step(&work, now)
            && let Some(tell) = &app.services.taskbar
        {
            tell(next);
        }
    }
    if app.taskbar.since.is_some() {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(LOOK_EVERY_S));
    }
}

/// The app quits: an icon that shows work goes back to a plain one.
pub fn quit(app: &mut SolveApp) {
    if std::mem::replace(&mut app.taskbar.told, Taskbar::Quitting) != Taskbar::Idle
        && let Some(tell) = &app.services.taskbar
    {
        tell(Taskbar::Quitting);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    fn at(key: &str, far: Option<f32>) -> (String, Option<f32>) {
        (key.to_string(), far)
    }

    /// Work shorter than a second never shows; longer work shows its per cent, told only when it
    /// changes, and the icon is plain again once it ended.
    #[test]
    fn the_icon_follows_work_that_takes_a_while() {
        let mut f = Follow::default();
        assert_eq!(f.step(&[at("save", Some(0.2))], 10.0), None);
        assert_eq!(f.step(&[], 10.5), None, "it never showed, so there is nothing to clear");
        assert_eq!(f.step(&[at("file:1", Some(0.1))], 20.0), None);
        assert_eq!(f.step(&[at("file:1", Some(0.259))], 21.0), Some(Taskbar::Percent(25)));
        assert_eq!(f.step(&[at("file:1", Some(0.2599))], 21.3), None);
        assert_eq!(f.step(&[at("file:1", Some(7.0))], 21.6), Some(Taskbar::Percent(100)));
        assert_eq!(f.step(&[at("file:1", Some(f32::NAN))], 21.9), Some(Taskbar::Percent(0)));
        assert_eq!(f.step(&[], 22.2), Some(Taskbar::Idle));
        assert_eq!(f.step(&[], 22.5), None);
    }

    /// Of several, the one shown stays until it ends; one that counts goes before one that doesn't.
    #[test]
    fn the_icon_stays_with_one_of_several() {
        let mut f = Follow::default();
        f.step(&[at("check", None)], 0.0);
        assert_eq!(f.step(&[at("check", None)], 1.0), Some(Taskbar::Busy));
        assert_eq!(f.step(&[at("check", None), at("save", Some(0.5))], 2.0), Some(Taskbar::Percent(50)));
        assert_eq!(f.step(&[at("meshing", Some(0.1)), at("check", None), at("save", Some(0.6))], 3.0), Some(Taskbar::Percent(60)));
        assert_eq!(f.step(&[at("meshing", Some(0.2)), at("check", None)], 4.0), Some(Taskbar::Percent(20)));
        assert_eq!(f.step(&[at("check", None)], 5.0), Some(Taskbar::Busy));
    }

    /// The app's own work reaches the icon without a frame being drawn, as in a minimized window,
    /// and what only waits its turn does not count.
    #[test]
    fn a_running_command_shows_on_the_icon_and_a_waiting_one_does_not() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", serde_json::json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let told = Rc::new(RefCell::new(Vec::new()));
        let hears = told.clone();
        h.app.services.taskbar = Some(Box::new(move |shown| hears.borrow_mut().push(shown)));
        let at = |h: &mut crate::scenario::Harness, time: f64| {
            let raw = egui::RawInput { time: Some(time), ..Default::default() };
            egui::Context::default().run_ui(raw, |ui| tick(&mut h.app, ui.ctx())).textures_delta.clear();
        };
        at(&mut h, 1.0);
        let (job, release) = crate::deferred::Deferred::held("edit.undo");
        h.app.deferred = Some(job);
        at(&mut h, 2.0);
        assert!(told.borrow().is_empty());
        at(&mut h, 3.5);
        assert_eq!(*told.borrow(), [Taskbar::Busy]);
        h.app.deferred = None;
        h.app.deferred_queue.push(("edit.redo".into(), serde_json::json!({}), crate::operations::serial()));
        at(&mut h, 5.0);
        assert_eq!(told.borrow().last(), Some(&Taskbar::Idle));
        quit(&mut h.app);
        assert_eq!(told.borrow().len(), 2, "a plain icon needs nothing at the end");
        drop(release);
    }
}
