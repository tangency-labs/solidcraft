//! What the sheet scene's provider keeps of a drawing once it closes: each view's and each
//! dimension's (or note's) entry as it was, all it drew and what that was drawn from, with its world
//! state let go, so a closed drawing keeps no model; for the drawing closed last, each view's
//! pictures' last pixels too, shown current again when the bodies look as they did. The drawing
//! opened again starts from them. The views' lines and their pictures' pixels are also kept in the
//! design's file ([`solidcraft_io::SheetView`]): a drawing opened from it starts from them as from
//! lines kept in memory ([`from_file`], [`saved`]).

use std::collections::BTreeMap;
use std::sync::Arc;

use solidcraft_doc::ModelState;
use solidcraft_doc::drawing::Drawing;
use solidcraft_doc::drawing::view::ResolvedView;
use solidcraft_io::{PictureData, SheetPixels, SheetView, ShownBody};

use super::{
    DimensionEntry, Drawn, DrawnFill, DrawnFrom, DrawnSketch, DrawnView, Entry, Looks, MAX_PICTURE_PIXEL_TESTS, Pixels, SketchContext, SourceInputs,
    SourceKey, Status, ThreadInfo, Vec2,
};

/// Each closed drawing's last lines, by drawing.
#[derive(Default)]
pub(super) struct KeptLines(BTreeMap<u64, Kept>);

/// A closed drawing's last lines: its views' and its dimensions' entries, by id.
#[derive(Clone, Default)]
pub(super) struct Kept {
    pub(super) views: BTreeMap<u64, Entry>,
    pub(super) dimensions: BTreeMap<u64, DimensionEntry>,
    pub(super) sketches: BTreeMap<u64, KeptSketch>,
    pub(super) fills: BTreeMap<u64, KeptFill>,
}

/// The authored sketch's last marks and the definitions used to solve them. Neither
/// the definitions nor the drawing-only context holds a document or a world state.
#[derive(Clone)]
pub(super) struct KeptSketch {
    pub(super) source: Arc<SourceInputs>,
    pub(super) context: Arc<SketchContext>,
    pub(super) drawn: DrawnSketch,
}

/// A closed drawing's last fill paint, without a document or a model state.
#[derive(Clone)]
pub(super) struct KeptFill {
    pub(super) source: Arc<SourceInputs>,
    pub(super) context: Arc<SketchContext>,
    pub(super) drawn: DrawnFill,
}

impl Kept {
    /// The entries of a drawing closing, kept whole but drawn from a world state that has gone, as
    /// [`super::Cache::redraw`]'s are: so they hold no model, and each is out of date once taken back.
    /// Its sketches and fills, which hold no world state, are the caller's to add.
    pub(super) fn closing(mut views: BTreeMap<u64, Entry>, mut dimensions: BTreeMap<u64, DimensionEntry>) -> Kept {
        let gone: Arc<ModelState> = Arc::default();
        views.values_mut().for_each(|view| view.state = gone.clone());
        dimensions.values_mut().for_each(|dimension| dimension.state = gone.clone());
        Kept { views, dimensions, ..Kept::default() }
    }
}

impl KeptLines {
    /// Keeps `kept` as drawing `drawing`'s. It has none kept already: they were taken back when it
    /// opened. Only the drawing closed last keeps its pictures' pixels (a picture can be 64 MB), so
    /// what is kept stays within one drawing's pictures.
    pub(super) fn keep(&mut self, drawing: u64, kept: Kept) {
        for other in self.0.values_mut() {
            other.views.values_mut().for_each(|view| view.pixels.clear());
        }
        self.0.insert(drawing, kept);
    }

    /// Drawing `drawing`'s, taken out.
    pub(super) fn take(&mut self, drawing: u64) -> Kept {
        self.0.remove(&drawing).unwrap_or_default()
    }

    /// Drawing `drawing`'s alone, copied, if it has any kept.
    pub(super) fn copy_of(&self, drawing: Option<u64>) -> KeptLines {
        KeptLines(drawing.and_then(|d| Some((d, self.0.get(&d)?.clone()))).into_iter().collect())
    }

    /// Forgets each drawing `exists` says is gone.
    pub(super) fn retain(&mut self, exists: impl Fn(u64) -> bool) {
        self.0.retain(|drawing, _| exists(*drawing));
    }

    /// Drawing `drawing`'s.
    pub(super) fn of(&self, drawing: u64) -> Option<&Kept> {
        self.0.get(&drawing)
    }
}

/// Drawing `d`'s lines its file kept ([`solidcraft_io::sheet_views`]), as lines kept in memory: each
/// view's that still draws as it did when it was saved. Whether they show what the model shows now
/// is asked as of any kept lines ([`super::keep_what_shows_the_same`]). Their lines name no body
/// (picking draws them again, [`super::line_at`]); their dimensions are read again. Each view's
/// pictures the file kept come with them ([`filed_pixels`]).
pub(super) fn from_file(d: &Drawing, filed: &solidcraft_io::FiledSheet) -> Kept {
    let gone: Arc<ModelState> = Arc::default();
    let kept = |saved: SheetView| -> Option<(u64, Entry)> {
        let view = d.resolve_view(saved.view).ok().filter(|view| view.flat.is_none() && digest(view) == saved.resolved)?;
        let frame =
            crate::drawing_view::frame_at(crate::drawing_view::frame_basis(&view), view.scale.value, saved.frame_centre, Vec2::ZERO, super::CMD)
                .ok()?;
        let shows = saved.shows.into_iter().map(|b| (b.path, b.body, b.reference, b.geometry, b.threads)).collect();
        let drawn = Drawn {
            group: Some(saved.group),
            status: Status::Drawn,
            stats: None,
            boundary: saved.boundary,
            frame: Some(frame),
            centre: saved.frame_centre,
            owners: None,
            why: saved.why,
            hatches: Vec::new(),
            chord_mm: Some(super::view_chord_mm(&view)),
        };
        // The file keeps a view with no overlays only ([`saved`]): its key is its own set alone.
        let shows = Some(Arc::new(SourceKey(vec![shows])));
        // With its own choices alone: the file doesn't say what the design hid, so a view that shows
        // only what the design shows is drawn again before its lines are current.
        let view = DrawnView::own(view);
        let pixels = saved.pictures.into_iter().filter_map(|picture| filed_pixels(&drawn, picture)).collect();
        Some((saved.view, Entry { state: gone.clone(), shows, view, drawn, marks: Vec::new(), serial: 0, pixels, retold: false }))
    };
    Kept { views: solidcraft_io::sheet_views(filed).into_iter().filter_map(kept).collect(), ..Kept::default() }
}

/// A picture's pixels the file kept, for the view `drawn` from the file: when the view still draws
/// that picture, their size is its grid at their dpi ([`super::window_grid`]) and their pixel tests
/// are within the renderer's limit, and only then decoded. Drawn from looks numbered as the file
/// says, for the lines numbered 0, which [`super::Cache::take_kept`] numbers again with them.
fn filed_pixels(drawn: &Drawn, picture: SheetPixels) -> Option<(u64, Pixels)> {
    let SheetPixels { source, looks, dpi, tests, size, data } = picture;
    let PictureData::Png(png) = data else { return None };
    let drawn_picture = super::pictures_of(drawn).find(|p| p.source == source)?;
    let grid = (dpi.is_finite() && dpi > 0.0).then(|| super::window_grid(drawn_picture, dpi).ok()).flatten()?;
    if [grid.width, grid.height] != size || tests > MAX_PICTURE_PIXEL_TESTS {
        return None;
    }
    let rows = solidcraft_io::sheet_picture_rows(&png, size)?;
    let from = DrawnFrom { serial: 0, looks: Arc::new(Looks::filed(looks)), dpi: Some(dpi) };
    Some((source, Pixels { grid, rows: Ok(rows), from, tests }))
}

/// View `id` as its file keeps it, when its entry is current: drawn as it draws now (`view`,
/// [`crate::drawing_view::drawn_view`]), from a model that showed `now`. A flat pattern view's lines
/// are quick to draw again, and aren't kept. Nor are a view's with overlays (#13048): the file keeps
/// one set of bodies a view shows, so it is drawn again when the design opens.
pub(super) fn saved(id: u64, entry: &Entry, view: &DrawnView, now: &SourceKey) -> Option<SheetView> {
    let Entry { drawn, shows, .. } = entry;
    let current = view.flat.is_none() && shows.as_deref() == Some(now) && entry.view == *view;
    let (true, Status::Drawn, Some(group), Some(_), [own]) = (current, &drawn.status, &drawn.group, drawn.frame, now.0.as_slice()) else {
        return None;
    };
    let shown = |(path, body, reference, geometry, threads): &(Vec<u64>, String, bool, u64, Vec<ThreadInfo>)| ShownBody {
        path: path.clone(),
        body: body.clone(),
        reference: *reference,
        geometry: *geometry,
        threads: threads.clone(),
    };
    Some(SheetView {
        view: id,
        resolved: digest(view),
        shows: own.iter().map(shown).collect(),
        group: group.clone(),
        boundary: drawn.boundary,
        frame_centre: drawn.centre,
        why: drawn.why.clone(),
        pictures: entry.pixels.iter().filter_map(|(source, pixels)| pixels.for_file(*source, entry.serial)).collect(),
    })
}

/// A view as it draws, as a number: the same in every run of one build (its `Debug` text holds no
/// hash map, and [`DefaultHasher::new`] is the same in each), which is the only build that reads it.
///
/// [`DefaultHasher::new`]: std::collections::hash_map::DefaultHasher::new
fn digest(view: &ResolvedView) -> u64 {
    number(view)
}

/// `value` as a number, by its `Debug` text: the same in every run of one build, as [`digest`] says.
pub(super) fn number(value: &impl std::fmt::Debug) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    format!("{value:?}").hash(&mut hasher);
    hasher.finish()
}
