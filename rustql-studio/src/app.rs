use std::path::PathBuf;

use eframe::egui;
use rustql::vm::StatementResult;

use crate::connection::session::{parent_or_current, ConnectionSession};
use crate::data_grid::{model::GridState, view as data_grid_view};

const PAGE_SIZE: usize = GridState::PAGE_SIZE;

pub struct RustqlStudioApp {
    session: ConnectionSession,
    database_path: String,
    tables: Vec<String>,
    selected_table: Option<String>,
    grid: GridState,
    sql: String,
    result_columns: Vec<String>,
    result_rows: Vec<Vec<String>>,
    diagnostic: Option<String>,
    status: String,
    show_results: bool,
}

impl Default for RustqlStudioApp {
    fn default() -> Self {
        Self {
            session: ConnectionSession::default(),
            database_path: String::new(),
            tables: Vec::new(),
            selected_table: None,
            grid: GridState::default(),
            sql: "SELECT * FROM ".to_owned(),
            result_columns: Vec::new(),
            result_rows: Vec::new(),
            diagnostic: None,
            status: "Choose or create a RustQL database to get started.".to_owned(),
            show_results: false,
        }
    }
}

impl RustqlStudioApp {
    fn open_database(&mut self, path: PathBuf) {
        match self.session.open(&path) {
            Ok(()) => {
                self.database_path = path.to_string_lossy().into_owned();
                self.refresh_tables();
                self.grid.clear();
                self.status = format!("Opened {}", self.database_path);
                if let Some(first) = self.tables.first().cloned() {
                    self.select_table(first);
                }
            }
            Err(error) => self.status = error,
        }
    }

    fn refresh_tables(&mut self) {
        self.tables = self.session.table_names();
        if self.selected_table.as_ref().is_some_and(|table| !self.tables.contains(table)) {
            self.selected_table = None;
            self.grid.clear();
        }
    }

    fn select_table(&mut self, table: String) {
        self.selected_table = Some(table);
        self.grid.clear();
        self.refresh_rows();
    }

    fn refresh_rows(&mut self) {
        let Some(table) = self.selected_table.clone() else { return; };
        match self.session.table_page(&table, self.grid.offset, PAGE_SIZE) {
            Ok(page) => {
                self.grid.schema = Some(page.schema);
                self.grid.rows = page.rows;
                self.grid.offset = page.offset;
                self.grid.has_more = page.has_more;
            }
            Err(error) => self.status = format!("Could not refresh table: {error}"),
        }
    }

    fn execute_sql(&mut self) {
        match self.session.execute(&self.sql) {
            Err(error) => {
                self.diagnostic = Some(error.clone());
                self.status = "Query failed".to_owned();
            }
            Ok(results) => {
                self.diagnostic = None;
                self.result_columns.clear();
                self.result_rows.clear();
                let mut commands = 0;
                for result in results {
                    match result {
                        StatementResult::Query(query) => {
                            self.result_columns = query.columns;
                            self.result_rows = query.rows.iter().map(|row| {
                                row.values.iter().map(crate::connection::session::format_value).collect()
                            }).collect();
                        }
                        StatementResult::Command { .. } => commands += 1,
                    }
                }
                if self.result_columns.is_empty() {
                    self.status = format!("Executed {commands} command(s).");
                } else {
                    self.status = format!("Query returned {} row(s).", self.result_rows.len());
                    self.show_results = true;
                }
                self.refresh_tables();
                if self.selected_table.as_ref().is_some_and(|table| self.tables.contains(table)) {
                    self.refresh_rows();
                }
            }
        }
    }

    fn picker_directory(&self) -> PathBuf {
        parent_or_current(self.session.path())
    }

    fn file_dialog(&self) -> rfd::FileDialog {
        rfd::FileDialog::new()
        .add_filter("Database files", &["db", "sqlite", "sqlite3"])
        .set_directory(self.picker_directory())
    }
}

impl eframe::App for RustqlStudioApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        egui::TopBottomPanel::top("toolbar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("Database");
                ui.add(egui::TextEdit::singleline(&mut self.database_path).desired_width(280.0));
                if ui.button("Browse…").clicked() {
                    if let Some(path) = self.file_dialog().pick_file() { self.open_database(path); }
                }
                if ui.button("New…").clicked() {
                    if let Some(path) = self.file_dialog().set_file_name("database.db").save_file() {
                        self.open_database(path);
                    }
                }
                if ui.button("Open / create").clicked() {
                    if self.database_path.trim().is_empty() {
                        self.status = "Enter a database path or use Browse / New.".to_owned();
                    } else {
                        self.open_database(PathBuf::from(self.database_path.trim()));
                    }
                }
                if self.session.is_open() && ui.button("Close").clicked() {
                    match self.session.close() {
                        Ok(()) => { self.tables.clear(); self.selected_table = None; self.grid.clear(); self.status = "Database closed.".to_owned(); }
                        Err(error) => self.status = error,
                    }
                }
                crate::connection::session::show_connection_status(ui, &self.session);
            });
        });
        egui::TopBottomPanel::bottom("status_bar").show(ctx, |ui| {
            ui.horizontal(|ui| { ui.label(&self.status); });
        });
        egui::SidePanel::left("explorer").resizable(true).default_width(230.0).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading("Explorer");
                if self.session.is_open() && ui.small_button("↻").on_hover_text("Refresh table list").clicked() { self.refresh_tables(); }
            });
            ui.separator();
            if !self.session.is_open() {
                ui.weak("Open a database to browse its tables.");
            } else if let Some(table) = crate::explorer::tree::show(ui, &self.database_path, &self.tables, self.selected_table.as_deref()) {
                self.select_table(table);
            }
        });
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("SQL editor");
            let run_clicked = crate::sql_editor::editor::show(ui, &mut self.sql);
            if run_clicked || (ui.input(|input| input.modifiers.ctrl && input.key_pressed(egui::Key::Enter))) {
                self.execute_sql();
            }
            crate::sql_editor::diagnostics::show(ui, self.diagnostic.as_deref());
            ui.separator();
            ui.horizontal(|ui| {
                if ui.selectable_label(!self.show_results, "Table data").clicked() { self.show_results = false; }
                if ui.selectable_label(self.show_results, "Query results").clicked() { self.show_results = true; }
                if !self.show_results {
                    if let Some(table) = self.selected_table.as_deref() { ui.strong(table); }
                    if ui.button("Refresh rows").clicked() { self.refresh_rows(); }
                }
            });
            ui.separator();
            if self.show_results {
                if self.result_columns.is_empty() {
                    ui.weak("Run a SELECT statement to view query results here.");
                } else {
                    egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
                        egui::Grid::new("query_results").striped(true).show(ui, |ui| {
                            for column in &self.result_columns { ui.strong(column); }
                            ui.end_row();
                            for row in &self.result_rows { for cell in row { ui.label(cell); } ui.end_row(); }
                        });
                    });
                }
            } else if let Some(schema) = self.grid.schema.as_ref() {
                egui::CollapsingHeader::new(format!("Schema — {}", schema.name)).default_open(true).show(ui, |ui| {
                    crate::explorer::schema_view::show(ui, schema);
                });
                ui.separator();
                if self.grid.rows.is_empty() { ui.weak("No rows in this table."); }
                data_grid_view::show(ui, schema, &self.grid.rows);
                ui.horizontal(|ui| {
                    if ui.add_enabled(self.grid.offset > 0, egui::Button::new("← Previous")).clicked() {
                        self.grid.offset = self.grid.offset.saturating_sub(PAGE_SIZE);
                        self.refresh_rows();
                    }
                    ui.label(format!("Rows {}–{}", self.grid.offset + 1, self.grid.offset + self.grid.rows.len()));
                    if ui.add_enabled(self.grid.has_more, egui::Button::new("Next →")).clicked() {
                        self.grid.offset += PAGE_SIZE;
                        self.refresh_rows();
                    }
                });
            } else if self.session.is_open() {
                ui.weak("Select a table in the explorer to inspect its schema and rows.");
            } else {
                ui.weak("Open a database to get started.");
            }
        });
    }
}
