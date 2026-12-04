use std::path::{Path, PathBuf};

use eframe::egui;
use rustql::storage::{Database, Row, TableSchema, Value};
use rustql::error::{StorageError};
use rustql::vm::StatementResult;

#[derive(Debug, Clone)]
pub struct TablePage {
    pub schema: TableSchema,
    pub rows: Vec<Row>,
    pub offset: usize,
    pub has_more: bool,
}

#[derive(Default)]
pub struct ConnectionSession {
    database: Option<Database>,
    path: Option<PathBuf>,
}

impl ConnectionSession {
    pub fn is_open(&self) -> bool {
        self.database.is_some()
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn open(&mut self, path: impl AsRef<Path>) -> Result<(), String> {
        let path = path.as_ref().to_path_buf();
        if let Some(mut current) = self.database.take() {
            if let Err(error) = current.close() {
                self.database = Some(current);
                return Err(format!("Could not close the current database: {error}"));
            }
        }

        let path_text = path.to_string_lossy();
        match Database::open(&path_text) {
            Ok(database) => {
                self.database = Some(database);
                self.path = Some(path);
                Ok(())
            }
            Err(error) => Err(format!("Could not open database: {error}")),
        }
    }

    pub fn close(&mut self) -> Result<(), String> {
        if let Some(mut database) = self.database.take() {
            if let Err(error) = database.close() {
                self.database = Some(database);
                return Err(format!("Could not close database: {error}"));
            }
        }
        self.path = None;
        Ok(())
    }

    pub fn table_names(&self) -> Vec<String> {
        self.database.as_ref().map(Database::table_names).unwrap_or_default()
    }

    pub fn schema(&self, table: &str) -> Option<TableSchema> {
        self.database
        .as_ref()
        .and_then(|database| database.table(table))
        .map(|entry| entry.schema.clone())
    }

    /// Reads only the requested window plus one extra row to determine whether
    /// another page exists. Row access stays behind the database session.
    pub fn table_page(&mut self, table: &str, offset: usize, limit: usize) -> Result<TablePage, String> {
        let database = self.database.as_mut().ok_or_else(|| "No database is open.".to_owned())?;
        let entry = database
            .table(table)
            .cloned()
            .ok_or_else(|| format!("Table `{table}` no longer exists."))?;
        let schema = entry.schema.clone();
        let mut cursor = rustql::btree::Cursor::table_start(&mut database.pager, entry.root_page_num)
            .map_err(|error| error.to_string())?;

        for _ in 0..offset {
            if cursor.end_of_table {
                break;
            }
            cursor.advance().map_err(|error| error.to_string())?;
        }

        let limit = limit.clamp(1, 500);
        let mut rows = Vec::with_capacity(limit);
        while !cursor.end_of_table && rows.len() <= limit {
            let row = {
                let bytes = cursor.value().map_err(|error| error.to_string())?;
                Row::from_bytes(bytes, &schema).map_err(|error| StorageError::Row(error).to_string())?
            };
            rows.push(row);
            cursor.advance().map_err(|error| error.to_string())?;
        }
        let has_more = rows.len() > limit;
        rows.truncate(limit);

        Ok(TablePage { schema, rows, offset, has_more })
    }

    pub fn execute(&mut self, sql: &str) -> Result<Vec<StatementResult>, String> {
        let database = self.database.as_mut().ok_or_else(|| "Open a database before running SQL.".to_owned())?;
        database.execute(sql).map_err(|error| error.to_string())
    }
}

pub fn format_value(value: &Value) -> String {
    match value {
        Value::Integer(value) => value.to_string(),
        Value::Text(value) => value.clone(),
        Value::Bool(value) => value.to_string(),
        Value::Null => "NULL".to_owned(),
    }
}

pub fn parent_or_current(path: Option<&Path>) -> PathBuf {
    path.and_then(Path::parent)
    .filter(|parent| !parent.as_os_str().is_empty())
    .map(Path::to_path_buf)
    .or_else(|| std::env::current_dir().ok())
    .unwrap_or_else(|| PathBuf::from("."))
}

pub fn show_connection_status(ui: &mut egui::Ui, session: &ConnectionSession) {
    if session.is_open() {
        ui.colored_label(egui::Color32::LIGHT_GREEN, "● Connected");
    } else {
        ui.colored_label(egui::Color32::GRAY, "● Not connected");
    }
}

