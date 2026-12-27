//! The sheet metal bodies made from surfaces a model state holds ([`crate::ModelState::surface_sheets`]).

use std::sync::Arc;

use crate::SurfaceSheet;

/// A model state's sheets made from surfaces, in order, each behind an `Arc` as the state's
/// sketches are. Every feature starts from a clone of the state before it, and the timeline keeps
/// each feature's state: a sheet held by value was copied whole into every one of them. Here a
/// clone shares the sheets, and a sheet is copied only when a feature changes it
/// ([`SurfaceSheets::get_mut`]) or puts another in its place ([`SurfaceSheets::set`]). Reads see
/// the sheets themselves; equality, `Debug` and the serialized form are those of a list of sheets.
#[derive(Clone, Default, PartialEq, solidcraft_derive::SerializeJson, serde::Deserialize)]
#[serde(transparent)]
pub struct SurfaceSheets(Vec<Arc<SurfaceSheet>>);

/// The sheets of a [`SurfaceSheets`], in order.
pub type Iter<'a> = std::iter::Map<std::slice::Iter<'a, Arc<SurfaceSheet>>, fn(&'a Arc<SurfaceSheet>) -> &'a SurfaceSheet>;

fn sheet(s: &Arc<SurfaceSheet>) -> &SurfaceSheet {
    s
}

impl SurfaceSheets {
    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter<'a>(&'a self) -> Iter<'a> {
        let read: fn(&'a Arc<SurfaceSheet>) -> &'a SurfaceSheet = sheet;
        self.0.iter().map(read)
    }

    pub fn get(&self, i: usize) -> Option<&SurfaceSheet> {
        self.0.get(i).map(sheet)
    }

    pub fn first(&self) -> Option<&SurfaceSheet> {
        self.0.first().map(sheet)
    }

    pub fn last(&self) -> Option<&SurfaceSheet> {
        self.0.last().map(sheet)
    }

    /// The sheet at `i` to change: its own copy, when another state shares it.
    pub fn get_mut(&mut self, i: usize) -> Option<&mut SurfaceSheet> {
        self.0.get_mut(i).map(Arc::make_mut)
    }

    /// Puts `sheet` in place of the sheet at `i` (without copying that one first). False when
    /// there is no sheet at `i`.
    pub fn set(&mut self, i: usize, sheet: SurfaceSheet) -> bool {
        let Some(slot) = self.0.get_mut(i) else { return false };
        *slot = Arc::new(sheet);
        true
    }

    pub fn push(&mut self, sheet: SurfaceSheet) {
        self.0.push(Arc::new(sheet));
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&SurfaceSheet) -> bool) {
        self.0.retain(|s| keep(sheet(s)));
    }

    pub fn shrink_to_fit(&mut self) {
        self.0.shrink_to_fit();
    }

    /// The sheets as shared: a sheet two states hold at the same address is one sheet in memory.
    pub(crate) fn shared(&self) -> impl Iterator<Item = &Arc<SurfaceSheet>> {
        self.0.iter()
    }
}

impl std::fmt::Debug for SurfaceSheets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

impl std::ops::Index<usize> for SurfaceSheets {
    type Output = SurfaceSheet;

    fn index(&self, i: usize) -> &SurfaceSheet {
        &self.0[i]
    }
}

impl<'a> IntoIterator for &'a SurfaceSheets {
    type Item = &'a SurfaceSheet;
    type IntoIter = Iter<'a>;

    fn into_iter(self) -> Iter<'a> {
        self.iter()
    }
}

impl From<Vec<SurfaceSheet>> for SurfaceSheets {
    fn from(sheets: Vec<SurfaceSheet>) -> Self {
        sheets.into_iter().collect()
    }
}

impl FromIterator<SurfaceSheet> for SurfaceSheets {
    fn from_iter<I: IntoIterator<Item = SurfaceSheet>>(sheets: I) -> Self {
        SurfaceSheets(sheets.into_iter().map(Arc::new).collect())
    }
}

impl FromIterator<Arc<SurfaceSheet>> for SurfaceSheets {
    fn from_iter<I: IntoIterator<Item = Arc<SurfaceSheet>>>(sheets: I) -> Self {
        SurfaceSheets(sheets.into_iter().collect())
    }
}
