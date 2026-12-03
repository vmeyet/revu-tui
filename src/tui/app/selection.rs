//! The lines selected in the diff, and who selected them: `V`, or a search for a range like `charge.rs:70-84`.
use super::{App, Open};

/// Where a selection starts; it runs from there to the cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SelectionStart {
    pub(super) row: usize,
    pub(super) by: SelectedBy,
}

/// Moving the cursor never changes it; only a new selection does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SelectedBy {
    /// With `V`: it stays until the reader drops or uses it.
    Reader,
    /// It goes with the search that made it.
    Search,
}

impl Open {
    /// The rows the selection covers, the cursor included; just the cursor without one.
    pub(crate) fn selection(&self) -> std::ops::RangeInclusive<usize> {
        let from = self.select_from.map_or(self.selected, |start| start.row);
        from.min(self.selected)..=from.max(self.selected)
    }

    pub(crate) fn is_selected(&self, index: usize) -> bool {
        self.select_from.is_some() && self.selection().contains(&index)
    }
}

impl App {
    /// The range a search selected goes; one made with `V` stays.
    pub(super) fn drop_searched_range(&mut self) {
        self.update_open(|open| Open { select_from: open.select_from.filter(|start| start.by == SelectedBy::Reader), ..open });
    }
}
