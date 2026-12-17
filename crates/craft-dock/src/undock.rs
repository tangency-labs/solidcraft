//! Feature `undock` (docs/docking-protocol.md, Undocking): the host moves the guest into a
//! top-level window of its own (`undock.out`) and back into its surfaces (`undock.in`); the user's
//! asks from inside the guest arrive as `undock.wanted`, and closing that window as
//! `undock.closed`, after which the guest is kept, docked again and hidden: a guest that goes with
//! its window (a page) carries what it holds in that note ([`Closed`]). On the desktop the guest process, its device and its state stay the same; on
//! the web the session moves to another page ([`crate::session::web::moving`]).
//!
//! The wire: [`HostRequest`] and [`GuestNote`]. The host's side is [`crate::host::Host`]'s on the
//! desktop; the guest's runner ([`crate::eframe_guest`], or the guest's page on the web) moves the
//! app. The app, through its egui context: while
//! undocked ([`undocked`], [`host`]) it shows what it shows when it runs alone (its title, menu and
//! status bar) and a way back into the host ("Dock in SolidCraft"). The host decides: the app only
//! asks, with [`ask`].

use serde::{Deserialize, Serialize};

use crate::session::{Empty, messages};

/// Feature `undock`.
pub const UNDOCK: (&str, u32) = ("undock", 1);

/// `undock.wanted`: the user asks, from inside the guest, for it to be `docked` in the host, or to
/// have a window of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wanted {
    pub docked: bool,
}

/// `undock.out`: where the guest's window goes, `[x, y, width, height]` in screen points (where the
/// host showed its panel); the window system's choice when absent.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Out {
    #[serde(default, with = "crate::protocol::wire::rect", skip_serializing_if = "Option::is_none")]
    pub rect: Option<[f32; 4]>,
}

/// `undock.closed`: the user closed the guest's own window. A guest whose app goes with its window
/// (a page in the browser) carries what it holds, as a move does ([`KeptState`]); one that stays
/// (a process on the desktop) carries nothing, and the host docks it back.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Closed {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept: Option<KeptState>,
}

/// What a closing guest page keeps: the guest's `state` (a JSON value it reads), and the lengths of
/// its blobs, which travel beside the note in order.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct KeptState {
    pub state: serde_json::Value,
    pub blobs: Vec<u64>,
}

/// A closed guest's state as the host keeps it until the guest is shown again: its `state` and its
/// blobs' bytes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Kept {
    pub state: serde_json::Value,
    pub blobs: Vec<Vec<u8>>,
}

messages! {
    /// The host's requests of feature `undock`, each answered once the move is done.
    pub enum HostRequest {
        "undock.out" (UNDOCK) => Out(Out) -> Empty,
        "undock.in" (UNDOCK) => In(Empty) -> Empty,
    }
}

messages! {
    /// The guest's notes of feature `undock`.
    pub enum GuestNote {
        "undock.wanted" (UNDOCK) => Wanted(Wanted),
        "undock.closed" (UNDOCK) => Closed(Closed),
    }
}

/// The host's name while the app is in its own window.
#[derive(Clone, Default)]
struct Undocked(Option<String>);

/// The user's ask, for the runner.
#[derive(Clone, Copy, Default)]
struct Asked(Option<bool>);

fn undocked_id() -> egui::Id {
    egui::Id::unique("craft_dock::undock::undocked")
}

fn asked_id() -> egui::Id {
    egui::Id::unique("craft_dock::undock::asked")
}

/// Whether the app runs in a top-level window of its own while it has a host.
pub fn undocked(ctx: &egui::Context) -> bool {
    host(ctx).is_some()
}

/// The name of the host the app runs in a window of its own beside ("Dock in SolidCraft"); `None`
/// while docked or alone.
pub fn host(ctx: &egui::Context) -> Option<String> {
    ctx.data(|data| data.get_temp::<Undocked>(undocked_id()).unwrap_or_default().0)
}

/// The user asks for the app to be `docked` in its host again, or to have a window of its own.
pub fn ask(ctx: &egui::Context, docked: bool) {
    ctx.data_mut(|data| data.insert_temp(asked_id(), Asked(Some(docked))));
}

/// The runner: the app now shows in its own window beside `host`, or (`None`) in the host's
/// panel again.
pub fn set_undocked(ctx: &egui::Context, host: Option<String>) {
    ctx.data_mut(|data| data.insert_temp(undocked_id(), Undocked(host)));
}

/// The runner: the user's newest ask since the last one taken.
pub fn take_ask(ctx: &egui::Context) -> Option<bool> {
    ctx.data_mut(|data| data.get_temp_mut_or_default::<Asked>(asked_id()).0.take())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_ask_is_taken_once() {
        let ctx = egui::Context::default();
        assert_eq!(take_ask(&ctx), None);
        ask(&ctx, false);
        ask(&ctx, true);
        assert_eq!(take_ask(&ctx), Some(true));
        assert_eq!(take_ask(&ctx), None);
    }
}
