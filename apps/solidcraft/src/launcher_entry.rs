//! Linux: how far long work is, as a bar on the app's icon in the taskbar or dock (#14787).
//!
//! The desktops share one way to say it, which came with Unity and is described at
//! <https://wiki.ubuntu.com/Unity/LauncherAPI>: the signal `Update` of
//! `com.canonical.Unity.LauncherEntry` on the session bus, sent to nobody in particular, with the
//! desktop entry's file name and what changed. KDE's task manager, Ubuntu's dock, Dash to Dock and
//! Plank listen for it; where nobody does, it is lost and nothing happens.
//!
//! There is no property for work that doesn't say how far it is, so the icon then shows an empty
//! bar. (`updating` is for an app that is being updated.)
//!
//! It is sent from a thread of its own, so a bus that hangs never holds the window up.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, SyncSender, channel, sync_channel};
use std::time::Duration;

use solidcraft_ui_egui::taskbar::Taskbar;
use zbus::blocking::Connection;
use zbus::zvariant::Value;

const INTERFACE: &str = "com.canonical.Unity.LauncherEntry";
/// The object it comes from: a number under this path, which a Snap's rules ask for too.
const PATH: &str = "/com/canonical/unity/launcherentry/1";
/// How long quitting waits for the bar to be taken off.
const LAST_WAIT: Duration = Duration::from_millis(200);

/// What to show, and whom to tell once it was sent (as the app quits).
type Told = (Taskbar, Option<SyncSender<()>>);

/// Start the thread that tells the desktop; the closure hands it what to show. `None` where there
/// is no thread for it. The bus is asked for with the first thing to show.
pub fn start() -> Option<Box<dyn Fn(Taskbar)>> {
    let (tell, told) = channel::<Told>();
    if let Err(e) = std::thread::Builder::new().name("taskbar".into()).spawn(move || send_all(&told)) {
        log::warn!("taskbar: no thread to show progress on the icon: {e}");
        return None;
    }
    Some(Box::new(move |shown| hand(&tell, shown)))
}

fn hand(tell: &Sender<Told>, shown: Taskbar) {
    let (sent, wait) = if shown == Taskbar::Quitting {
        let (sent, wait) = sync_channel(1);
        (Some(sent), Some(wait))
    } else {
        (None, None)
    };
    if tell.send((shown, sent)).is_ok()
        && let Some(wait) = wait
    {
        let _ = wait.recv_timeout(LAST_WAIT);
    }
}

fn send_all(told: &Receiver<Told>) {
    // Without a bus or after a send that failed, the receiver goes and the rest is not sent.
    let mut bus = None;
    while let Ok((shown, sent)) = told.recv() {
        if bus.is_none() {
            match Connection::session() {
                Ok(connection) => bus = Some(connection),
                Err(e) => {
                    log::info!("taskbar: no session bus to show progress on the icon ({e})");
                    return;
                }
            }
        }
        let Some(connection) = &bus else { return };
        if let Err(e) = send(connection, shown) {
            log::info!("taskbar: progress on the icon could not be sent ({e})");
            return;
        }
        if let Some(sent) = sent {
            let _ = sent.send(());
        }
    }
}

fn send(connection: &Connection, shown: Taskbar) -> zbus::Result<()> {
    let entry = format!("application://{}.desktop", crate::APP_ID);
    connection.emit_signal(None::<&str>, PATH, INTERFACE, "Update", &(entry, properties(shown)))
}

/// Always both, so a taskbar started since shows the right thing from the next one on.
fn properties(shown: Taskbar) -> HashMap<&'static str, Value<'static>> {
    let (visible, percent) = match shown {
        Taskbar::Idle | Taskbar::Quitting => (false, 0),
        Taskbar::Busy => (true, 0),
        Taskbar::Percent(percent) => (true, percent.min(100)),
    };
    HashMap::from([("progress", Value::F64(f64::from(percent) / 100.0)), ("progress-visible", Value::Bool(visible))])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shows(shown: Taskbar) -> (f64, bool) {
        let p = properties(shown);
        assert_eq!(p.len(), 2);
        match (&p["progress"], &p["progress-visible"]) {
            (Value::F64(far), Value::Bool(visible)) => (*far, *visible),
            other => panic!("the desktops read a double and a boolean: {other:?}"),
        }
    }

    /// What the desktops are told: how far as 0 to 1, an empty bar for work that doesn't say, and
    /// none when there is none.
    #[test]
    fn the_icon_gets_a_bar_only_while_there_is_work() {
        assert_eq!(shows(Taskbar::Percent(25)), (0.25, true));
        assert_eq!(shows(Taskbar::Percent(255)), (1.0, true));
        assert_eq!(shows(Taskbar::Busy), (0.0, true));
        assert_eq!(shows(Taskbar::Idle), (0.0, false));
        assert_eq!(shows(Taskbar::Quitting), (0.0, false));
    }

    /// The signal goes out as described. Run in a bus of its own, as other tests' machines may have none:
    /// `dbus-run-session -- cargo test -p solidcraft --lib -- --ignored the_signal_reaches`.
    #[test]
    #[ignore = "needs a session bus"]
    fn the_signal_reaches_who_listens_on_the_session_bus() {
        let listener = Connection::session().unwrap();
        let rule = format!("type='signal',interface='{INTERFACE}',member='Update'");
        let heard = zbus::blocking::MessageIterator::for_match_rule(rule.as_str(), &listener, None).unwrap();
        let tell = start().unwrap();
        tell(Taskbar::Percent(40));
        tell(Taskbar::Quitting);
        let wanted = [(0.4, true), (0.0, false)];
        // `wanted` first: asked for one more, `heard` would wait for good.
        for ((far, visible), message) in wanted.into_iter().zip(heard) {
            let message = message.unwrap();
            assert_eq!(message.header().path().unwrap().as_str(), PATH);
            let body = message.body();
            let (entry, p): (String, HashMap<String, zbus::zvariant::OwnedValue>) = body.deserialize().unwrap();
            assert_eq!(entry, "application://io.tangencylabs.solidcraft.desktop");
            assert_eq!((f64::try_from(&p["progress"]).unwrap(), bool::try_from(&p["progress-visible"]).unwrap()), (far, visible));
        }
    }
}
