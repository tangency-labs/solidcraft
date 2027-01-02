//! Handling of xdg toplevel icon manager, which is used for icon setting requests.
//!
//! SolidCraft: backport of rust-windowing/winit#4288 (winit 0.31). The icon name and the size check
//! are ours.

use sctk::globals::GlobalData;
use sctk::reexports::client::globals::{BindError, GlobalList};
use sctk::reexports::client::{delegate_dispatch, Connection, Dispatch, Proxy, QueueHandle};
use sctk::reexports::protocols::xdg::toplevel_icon::v1::client::xdg_toplevel_icon_manager_v1::XdgToplevelIconManagerV1;
use sctk::reexports::protocols::xdg::toplevel_icon::v1::client::xdg_toplevel_icon_v1::XdgToplevelIconV1;

use crate::platform_impl::wayland::state::WinitState;
use crate::platform_impl::PlatformIcon;

#[derive(Debug)]
pub struct XdgToplevelIconManagerState {
    xdg_toplevel_icon_manager: XdgToplevelIconManagerV1,
}

impl XdgToplevelIconManagerState {
    pub fn bind(
        globals: &GlobalList,
        queue_handle: &QueueHandle<WinitState>,
    ) -> Result<Self, BindError> {
        let xdg_toplevel_icon_manager = globals.bind(queue_handle, 1..=1, GlobalData)?;
        Ok(Self { xdg_toplevel_icon_manager })
    }

    pub fn global(&self) -> &XdgToplevelIconManagerV1 {
        &self.xdg_toplevel_icon_manager
    }
}

/// Whether the protocol takes this icon. A buffer that is not square is a protocol error, which
/// ends the connection and the application with it.
pub(crate) fn is_valid_icon(icon: &PlatformIcon) -> bool {
    icon.width > 0 && icon.width == icon.height
}

impl Dispatch<XdgToplevelIconManagerV1, GlobalData, WinitState> for XdgToplevelIconManagerState {
    fn event(
        _state: &mut WinitState,
        _proxy: &XdgToplevelIconManagerV1,
        _event: <XdgToplevelIconManagerV1 as Proxy>::Event,
        _data: &GlobalData,
        _conn: &Connection,
        _qhandle: &QueueHandle<WinitState>,
    ) {
        // The preferred icon sizes: the application gives one icon, so there is nothing to choose.
    }
}

impl Dispatch<XdgToplevelIconV1, GlobalData, WinitState> for XdgToplevelIconManagerState {
    fn event(
        _state: &mut WinitState,
        _proxy: &XdgToplevelIconV1,
        _event: <XdgToplevelIconV1 as Proxy>::Event,
        _data: &GlobalData,
        _conn: &Connection,
        _qhandle: &QueueHandle<WinitState>,
    ) {
        // No events.
    }
}

delegate_dispatch!(WinitState: [XdgToplevelIconManagerV1: GlobalData] => XdgToplevelIconManagerState);
delegate_dispatch!(WinitState: [XdgToplevelIconV1: GlobalData] => XdgToplevelIconManagerState);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_square_icons_are_sent() {
        let icon = |width: u32, height: u32| {
            PlatformIcon::from_rgba(vec![0; (width * height * 4) as usize], width, height).unwrap()
        };
        assert!(is_valid_icon(&icon(1, 1)));
        assert!(is_valid_icon(&icon(64, 64)));
        assert!(!is_valid_icon(&icon(64, 32)));
        assert!(!is_valid_icon(&icon(0, 0)));
    }
}
