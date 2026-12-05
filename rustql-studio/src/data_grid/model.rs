use rustql::storage::{Row, TableSchema};

#[derive(Default)]
pub struct GridState {
    pub schema: Option<TableSchema>,
    pub rows: Vec<Row>,
    pub offset: usize,
    pub has_more: bool,
    pub selected_row: Option<usize>,
    pub snapshot_time: Option<String>,
}

impl GridState {
    pub const PAGE_SIZE: usize = 50;

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}
