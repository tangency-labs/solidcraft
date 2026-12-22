//! What egui has no word for about a viewport's native window, passed between the runner and the UI
//! through the context's memory: the window's handle, the window that owns it, and
//! macOS's traffic lights.

use egui::{Context, Id, ViewportId};

fn handle_key(viewport: ViewportId) -> Id {
    Id::unique("solidcraft-native-window").with(viewport)
}

fn buttons_key(viewport: ViewportId) -> Id {
    Id::unique("solidcraft-title-bar-buttons-hidden").with(viewport)
}

/// The native window `viewport` is shown in: the window handle (`HWND`) on Windows, `None`
/// elsewhere and before the window opens. Code that answers the system for a window (its hit
/// test, say) is given this handle by the system, and finds what the viewport laid out by it.
pub fn window(ctx: &Context, viewport: ViewportId) -> Option<u64> {
    ctx.data(|data| data.get_temp(handle_key(viewport)))
}

/// Say which native window `viewport` is shown in (the runner, before each of its passes).
pub fn set_window(ctx: &Context, viewport: ViewportId, window: Option<u64>) {
    ctx.data_mut(|data| match window {
        Some(window) => {
            data.insert_temp(handle_key(viewport), window);
        }
        None => {
            data.remove::<u64>(handle_key(viewport));
        }
    });
}

fn owner_key(viewport: ViewportId) -> Id {
    Id::unique("solidcraft-native-owner").with(viewport)
}

/// Name the viewport whose window owns `viewport`'s, for as long as it is shown: a window stays
/// above its owner and is minimised with it. Unless named, that is the viewport it is shown from.
pub fn set_owner(ctx: &Context, viewport: ViewportId, owner: ViewportId) {
    ctx.data_mut(|data| data.insert_temp(owner_key(viewport), owner));
}

/// The viewport whose window owns `viewport`'s, which is shown from `parent`.
#[cfg_attr(target_arch = "wasm32", expect(dead_code, reason = "the runner is native only"))]
pub(crate) fn owner(ctx: &Context, viewport: ViewportId, parent: ViewportId) -> Option<ViewportId> {
    let named = ctx.data(|data| data.get_temp(owner_key(viewport)));
    Some(named.unwrap_or(parent)).filter(|owner| *owner != viewport)
}

/// Drop what is kept for a `viewport` that is no longer shown.
#[cfg_attr(target_arch = "wasm32", expect(dead_code, reason = "the runner is native only"))]
pub(crate) fn forget(ctx: &Context, viewport: ViewportId) {
    ctx.data_mut(|data| {
        data.remove::<u64>(handle_key(viewport));
        data.remove::<ViewportId>(owner_key(viewport));
        data.remove::<bool>(buttons_key(viewport));
    });
}

/// Hide or show the traffic lights of the current viewport's window once this pass is done (macOS;
/// nothing elsewhere). A window not open yet takes it when it is.
pub fn hide_title_bar_buttons(ctx: &Context, hidden: bool) {
    // Read before the lock below: the context can't be read inside it.
    let viewport = ctx.viewport_id();
    ctx.data_mut(|data| data.insert_temp(buttons_key(viewport), hidden));
}

/// The last [`hide_title_bar_buttons`] of `viewport` not yet applied to its window.
#[cfg_attr(target_arch = "wasm32", expect(dead_code, reason = "the runner is native only"))]
pub(crate) fn take_title_bar_buttons(ctx: &Context, viewport: ViewportId) -> Option<bool> {
    ctx.data_mut(|data| data.remove_temp(buttons_key(viewport)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_viewport_has_its_own_window_until_it_closes() {
        let ctx = Context::default();
        let pop_out = ViewportId::from_hash_of("pop-out");
        set_window(&ctx, ViewportId::ROOT, Some(1));
        set_window(&ctx, pop_out, Some(2));
        assert_eq!((window(&ctx, ViewportId::ROOT), window(&ctx, pop_out)), (Some(1), Some(2)));
        forget(&ctx, pop_out);
        assert_eq!((window(&ctx, ViewportId::ROOT), window(&ctx, pop_out)), (Some(1), None));
    }

    /// #20963: a pop-out belongs to the window it was opened from; a drag's preview to the one the
    /// drag came from, wherever it is shown from. The main window belongs to none.
    #[test]
    fn a_window_is_owned_by_the_one_it_is_shown_from_unless_another_is_named() {
        let ctx = Context::default();
        let [view, preview] = ["view", "preview"].map(ViewportId::from_hash_of);
        assert_eq!(owner(&ctx, ViewportId::ROOT, ViewportId::ROOT), None);
        assert_eq!(owner(&ctx, view, ViewportId::ROOT), Some(ViewportId::ROOT));
        set_owner(&ctx, preview, view);
        assert_eq!(owner(&ctx, preview, ViewportId::ROOT), Some(view));
        forget(&ctx, preview);
        assert_eq!(owner(&ctx, preview, ViewportId::ROOT), Some(ViewportId::ROOT));
    }

    #[test]
    fn the_last_wish_for_the_title_bar_buttons_is_taken_once() {
        let ctx = Context::default();
        hide_title_bar_buttons(&ctx, true);
        hide_title_bar_buttons(&ctx, false);
        assert_eq!(take_title_bar_buttons(&ctx, ViewportId::from_hash_of("other")), None);
        assert_eq!(take_title_bar_buttons(&ctx, ViewportId::ROOT), Some(false));
        assert_eq!(take_title_bar_buttons(&ctx, ViewportId::ROOT), None);
    }
}
