//! Feature `view` for an app run by [`crate::eframe_guest::run`] with
//! [`crate::eframe_guest::Options::view`]: one view of the design in the host and the app. The
//! host's view reaches the app before a pass ([`take`]); the app shows it in its viewport, and
//! reports the user's own changes there ([`report`]), which the runner sends to the host.

use crate::protocol::ViewState;

#[derive(Clone, Default)]
struct Given(Option<ViewState>);

#[derive(Clone, Default)]
struct Reported(Option<ViewState>);

fn given_id() -> egui::Id {
    egui::Id::unique("craft_dock::view::given")
}

fn reported_id() -> egui::Id {
    egui::Id::unique("craft_dock::view::reported")
}

/// The host's newest view, when one came since the last call.
pub fn take(ctx: &egui::Context) -> Option<ViewState> {
    ctx.data_mut(|data| data.get_temp_mut_or_default::<Given>(given_id()).0.take())
}

/// The user changed the view in the app's viewport: the host takes it as its own. Only the last
/// view reported in a pass is sent.
pub fn report(ctx: &egui::Context, view: ViewState) {
    ctx.data_mut(|data| data.get_temp_mut_or_default::<Reported>(reported_id()).0 = Some(view));
}

/// The runner: hand the host's view to the app before a pass; a newer one replaces one not taken.
pub(crate) fn give(ctx: &egui::Context, view: ViewState) {
    ctx.data_mut(|data| data.get_temp_mut_or_default::<Given>(given_id()).0 = Some(view));
}

/// The runner: the view the app reported in the last pass.
pub(crate) fn reported(ctx: &egui::Context) -> Option<ViewState> {
    ctx.data_mut(|data| data.get_temp_mut_or_default::<Reported>(reported_id()).0.take())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::protocol::{Grid, GridPlane, UpAxis, VisualStyle};

    pub(crate) fn view(yaw: f64) -> ViewState {
        ViewState {
            target: [60.0, 15.0, 0.0],
            yaw,
            pitch: 0.45,
            roll: 0.0,
            distance: 260.0,
            fov: 0.0,
            up: UpAxis::Z,
            style: VisualStyle::Wireframe,
            grid: Grid { shown: true, plane: GridPlane::Ground, follows_view: true, bounds: Some([[0.0, 0.0, 0.0], [120.0, 30.0, 10.0]]) },
            unit: 0.001,
        }
    }

    #[test]
    fn the_newest_view_reaches_the_app_and_its_change_the_runner_once() {
        let ctx = egui::Context::default();
        give(&ctx, view(0.1));
        give(&ctx, view(0.2));
        assert_eq!(take(&ctx), Some(view(0.2)));
        assert_eq!(take(&ctx), None);
        report(&ctx, view(0.3));
        report(&ctx, view(0.4));
        assert_eq!(reported(&ctx), Some(view(0.4)));
        assert_eq!(reported(&ctx), None);
    }
}
