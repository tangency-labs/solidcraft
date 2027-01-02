//! What each view of the design drew last, for the lists a click or a drag is looked up in.
//!
//! A view reads the pointer before it paints, so it looks in what it drew the frame before. With
//! several views side by side, or in several windows, another view has painted since. Each such list
//! ([`turn_to`]) is therefore put away when another view's turn begins, and the list of the view
//! whose turn it is comes back (#41133). Between frames they are those of the view painted last.

use std::cell::{Cell, RefCell};

/// A view: its window, and its own id as a tile of it (`None` untiled, alone in its window).
pub(crate) type View = (egui::ViewportId, Option<u64>);

/// As many views as a design can have; past that the one put away first drops out, a closed one before
/// any still shown.
const VIEWS: usize = solidcraft_views::MAX_VIEWS;

/// A list's contents for the views whose turn it is not.
pub(crate) struct Kept<T>(Vec<(View, Vec<T>)>);

impl<T> Kept<T> {
    pub(crate) const fn new() -> Self {
        Kept(Vec::new())
    }

    /// Puts `list` away as what `from` drew, and gives it what `to` drew last (nothing for a view
    /// that has not painted).
    fn turn(&mut self, list: &mut Vec<T>, from: View, to: View) {
        let drew = self.0.iter().position(|(view, _)| *view == to).map(|at| self.0.remove(at).1);
        let was = std::mem::replace(list, drew.unwrap_or_default());
        self.0.retain(|(view, _)| *view != from);
        if self.0.len() >= VIEWS {
            self.0.remove(0);
        }
        self.0.push((from, was));
    }
}

/// [`Kept::turn`] of a list and what is kept of it, as their modules hold them.
pub(crate) fn turn<T: 'static>(
    list: &'static std::thread::LocalKey<RefCell<Vec<T>>>,
    kept: &'static std::thread::LocalKey<RefCell<Kept<T>>>,
    from: View,
    to: View,
) {
    list.with(|list| kept.with(|kept| kept.borrow_mut().turn(&mut list.borrow_mut(), from, to)));
}

thread_local! {
    /// The view whose lists are out.
    static NOW: Cell<Option<View>> = const { Cell::new(None) };
}

/// View `to` is drawn from here on: the lists of what was drawn are its own.
pub(crate) fn turn_to(to: View) {
    let Some(from) = NOW.with(|now| now.replace(Some(to))).filter(|from| *from != to) else { return };
    crate::dim_view::turn_view(from, to);
    crate::model_weld_symbols::turn_view(from, to);
    crate::place_gizmo::turn_view(from, to);
    crate::sketch_group_canvas::turn_view(from, to);
    crate::sketch_tools::turn_view(from, to);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_comes_back_as_its_view_left_it() {
        let view = |id| (egui::ViewportId::ROOT, Some(id));
        let mut kept = Kept::new();
        let mut list = vec!["a"];
        kept.turn(&mut list, view(1), view(2));
        assert!(list.is_empty(), "the second view has drawn nothing yet");
        list = vec!["b", "c"];
        kept.turn(&mut list, view(2), view(1));
        assert_eq!(list, ["a"]);
        list = vec!["d"];
        kept.turn(&mut list, view(1), view(2));
        assert_eq!(list, ["b", "c"]);
        kept.turn(&mut list, view(2), view(1));
        assert_eq!(list, ["d"], "what it drew last, not first");
        // Views closed since drop out.
        for id in 2..200 {
            kept.turn(&mut list, view(id - 1), view(id));
        }
        assert!(kept.0.len() <= VIEWS);
    }
}
