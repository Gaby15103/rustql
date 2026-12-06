pub mod catalog;
pub mod database;
pub mod pager;
pub mod record;
pub mod schema;
pub mod catalog_format;
pub(crate) mod journal;

pub use catalog::{Catalog, TableEntry};
pub use database::Database;
pub use pager::{Pager, PAGE_SIZE, TABLE_MAX_PAGES};
pub use record::{Row, Value, ROW_SIZE, ROW_SIZE_V1, MAX_COLUMNS, NULL_BITMAP_SIZE};
pub use schema::{Column, RowError, TableSchema, ValueType, ForeignKey};
pub use catalog_format::{
    decode as decode_catalog, decode_versioned as decode_catalog_versioned,
    encode as encode_catalog, FORMAT_VERSION,
};