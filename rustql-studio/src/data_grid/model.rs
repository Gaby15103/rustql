use rustql::storage::Row;
use rustql::storage::TableSchema;

#[derive(Default)]
pub struct GridState {
    pub schema: Option<TableSchema>,
    pub rows: Vec<Row>,
    pub offset: usize,
    pub has_more: bool,
}

impl GridState {
    pub const PAGE_SIZE: usize = 100;

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}
