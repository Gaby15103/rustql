use std::path::{Path, PathBuf};

use eframe::egui;
use rustql::storage::{Row, TableSchema, Value};
use rustql::vm::StatementResult;

use crate::connection::session::{format_value, ConnectionSession};
use crate::data_grid::model::GridState;
use crate::data_grid::view as data_grid_view;

pub struct RustqlStudioApp {
    session: ConnectionSession,
    database_path: String,
    tables: Vec<String>,
    selected_table: Option<String>,
    grid: GridState,
    sql: String,
    filter: String,
    diagnostic: Option<String>,
    status: String,
    query_results: Option<(Vec<String>, Vec<Vec<String>>)>,
    active_view: WorkspaceView,
    last_picker_directory: Option<PathBuf>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WorkspaceView {
    Table,
    Query,
}

impl Default for RustqlStudioApp {
    fn default() -> Self {
        Self {
            session: ConnectionSession::default(),
            database_path: String::new(),
            tables: Vec::new(),
            selected_table: None,
            grid: GridState::default(),
            sql: String::new(),
            filter: String::new(),
            diagnostic: None,
            status: "Open or create a RustQL database to get started.".to_owned(),
            query_results: None,
            active_view: WorkspaceView::Table,
            last_picker_directory: None,
        }
    }
}

impl RustqlStudioApp {
    fn open_database(&mut self, path: PathBuf) {
        match self.session.open(&path) {
            Ok(()) => {
                self.database_path = path.to_string_lossy().into_owned();
                self.last_picker_directory = path.parent().map(Path::to_path_buf);
                self.refresh_tables();
                self.grid.clear();
                self.status = format!("Connected · {}", self.database_path);

                if let Some(first_table) = self.tables.first().cloned() {
                    self.select_table(first_table);
                }
            }
            Err(error) => self.status = error,
        }
    }

    fn refresh_tables(&mut self) {
        self.tables = self.session.table_names();

        if self
            .selected_table
            .as_ref()
            .is_some_and(|table| !self.tables.contains(table))
        {
            self.selected_table = None;
            self.grid.clear();
        }
    }

    fn select_table(&mut self, table: String) {
        self.selected_table = Some(table);
        self.grid.clear();
        self.filter.clear();
        self.refresh_rows();
    }

    fn refresh_rows(&mut self) {
        let Some(table) = self.selected_table.clone() else {
            return;
        };

        match self
            .session
            .table_page(&table, self.grid.offset, GridState::PAGE_SIZE)
            {
                Ok(page) => {
                    self.grid.schema = Some(page.schema);
                    self.grid.rows = page.rows;
                    self.grid.offset = page.offset;
                    self.grid.has_more = page.has_more;
                    self.grid.snapshot_time = Some(
                        chrono_like_time(),
                    );
                    self.grid.selected_row = None;
                    self.status = format!(
                        "Loaded {} row(s) from `{table}`.",
                        self.grid.rows.len()
                    );
                }
                Err(error) => {
                    self.diagnostic = Some(error.clone());
                    self.status = format!("Could not refresh rows: {error}");
                }
            }
    }

    fn execute_sql(&mut self) {
        match self.session.execute(&self.sql) {
            Err(error) => {
                self.diagnostic = Some(error.clone());
                self.status = "Query failed.".to_owned();
            }
            Ok(results) => {
                self.diagnostic = None;
                let mut last_query = None;
                let mut commands = 0;

                for result in results {
                    match result {
                        StatementResult::Query(query) => {
                            last_query = Some(query);
                        }
                        StatementResult::Command { .. } => commands += 1,
                    }
                }

                if let Some(query) = last_query {
                    let row_count = query.rows.len();
                    let columns = query.columns;
                    let rows = query
                        .rows
                        .into_iter()
                        .map(|row| row.values.iter().map(format_value).collect())
                        .collect();

                    self.query_results = Some((columns, rows));
                    self.active_view = WorkspaceView::Query;
                    self.status = format!("Query returned {row_count} row(s).");
                } else {
                    self.query_results = None;
                    self.status = format!("Executed {commands} command(s).");
                }

                self.refresh_tables();

                if self
                    .selected_table
                    .as_ref()
                    .is_some_and(|table| self.tables.contains(table))
                {
                    self.refresh_rows();
                }
            }
        }
    }

    fn edit_selected_row_in_sql(&mut self) {
        let (Some(schema), Some(row_index)) =
            (self.grid.schema.as_ref(), self.grid.selected_row)
            else {
                self.status = "Select a row first.".to_owned();
                return;
            };

        let Some(row) = self.grid.rows.get(row_index) else {
            self.status = "The selected row is no longer loaded.".to_owned();
            return;
        };

        let Some(table) = self.selected_table.as_deref() else {
            return;
        };

        self.sql = build_update_sql(table, schema, row);
        self.active_view = WorkspaceView::Query;
        self.diagnostic = None;
        self.status = "Generated an UPDATE statement. Review it before running.".to_owned();
    }

    fn picker(&self) -> rfd::FileDialog {
        let mut dialog = rfd::FileDialog::new()
            .add_filter("RustQL database", &["rustql", "db", "sqlite", "sqlite3"]);

        let directory = self
            .last_picker_directory
            .clone()
            .or_else(|| {
                self.session
                .path()
                .and_then(Path::parent)
                .map(Path::to_path_buf)
            })
            .or_else(|| std::env::current_dir().ok());

        if let Some(directory) = directory {
            dialog = dialog.set_directory(directory);
        }

        dialog
    }

    fn show_query_results(&self, ui: &mut egui::Ui) {
        let Some((columns, rows)) = &self.query_results else {
            ui.weak("Run a SELECT statement to show results here.");
            return;
        };

        egui::ScrollArea::both()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::Grid::new("query_results")
                    .striped(true)
                    .show(ui, |ui| {
                        for column in columns {
                            ui.strong(column);
                        }
                        ui.end_row();

                        for row in rows {
                            for cell in row {
                                ui.label(cell);
                            }
                            ui.end_row();
                        }
                    });
            });
    }

    fn show_table(&mut self, ui: &mut egui::Ui) {
        let schema: Option<TableSchema> = self.grid.schema.clone();
        let rows: Vec<Row> = self.grid.rows.clone();
        let selected_row = self.grid.selected_row;
        let filter = self.filter.clone();

        ui.horizontal(|ui| {
            ui.heading(
                self.selected_table
                .as_deref()
                .unwrap_or("Select a table"),
            );

            if self.selected_table.is_some() {
                ui.with_layout(
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        if ui.button("↻  Refresh data").clicked() {
                            self.refresh_rows();
                        }
                        if let Some(snapshot) = &self.grid.snapshot_time {
                            ui.weak(format!("Snapshot · {snapshot}"));
                        }
                    },
                );
            }
        });

        ui.horizontal(|ui| {
            if ui.button("＋  Add row").clicked() {
                self.status = "Row insertion is not implemented yet; use the SQL editor.".to_owned();
            }

            if ui.button("✎  Edit in SQL").clicked() {
                self.edit_selected_row_in_sql();
            }

            ui.separator();
            ui.label("Filter");
            ui.add(
                egui::TextEdit::singleline(&mut self.filter)
                .desired_width(190.0)
                .hint_text("Filter loaded rows…"),
            );

            ui.with_layout(
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    ui.label(format!("{} loaded", self.grid.rows.len()));
                },
            );
        });

        ui.separator();

        if let Some(schema) = schema {
            egui::CollapsingHeader::new(format!("Schema · {}", schema.name))
                .default_open(false)
                .show(ui, |ui| crate::explorer::schema_view::show(ui, &schema));

            let clicked = data_grid_view::show(
                ui,
                &schema,
                &rows,
                selected_row,
                &filter,
            );

            if let Some(row_index) = clicked {
                self.grid.selected_row = Some(row_index);
            }

            ui.separator();
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(self.grid.offset > 0, egui::Button::new("← Previous"))
                    .clicked()
                {
                    self.grid.offset =
                        self.grid.offset.saturating_sub(GridState::PAGE_SIZE);
                    self.refresh_rows();
                }

                ui.label(format!(
                    "Rows {}–{}",
                    self.grid.offset + usize::from(!self.grid.rows.is_empty()),
                    self.grid.offset + self.grid.rows.len()
                ));

                if ui
                    .add_enabled(self.grid.has_more, egui::Button::new("Next →"))
                    .clicked()
                {
                    self.grid.offset += GridState::PAGE_SIZE;
                    self.refresh_rows();
                }
            });

            if let Some(row_index) = self.grid.selected_row {
                if let Some(row) = self.grid.rows.get(row_index) {
                    show_selected_row(ui, &schema, row, row_index + 1);
                }
            }
        } else if self.session.is_open() {
            ui.weak("Choose a table in the explorer to browse its schema and rows.");
        } else {
            ui.weak("Open a database to get started.");
        }
    }
}

impl eframe::App for RustqlStudioApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        egui::TopBottomPanel::top("top_bar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("R_")
                    .strong()
                    .color(egui::Color32::from_rgb(25, 25, 28)),
                );
                ui.label(egui::RichText::new("RustQL").strong());
                ui.weak("Studio");
                ui.separator();

                ui.add(
                    egui::TextEdit::singleline(&mut self.database_path)
                    .desired_width(260.0)
                    .hint_text("Database file path"),
                );

                if ui.button("Browse…").clicked() {
                    if let Some(path) = self.picker().pick_file() {
                        self.open_database(path);
                    }
                }

                if ui.button("New…").clicked() {
                    if let Some(path) = self
                        .picker()
                        .set_file_name("database.rustql")
                        .save_file()
                    {
                        self.open_database(path);
                    }
                }

                if ui.button("Open / create").clicked() {
                    let path = self.database_path.trim();
                    if path.is_empty() {
                        self.status = "Enter a database path or use Browse / New.".to_owned();
                    } else {
                        self.open_database(PathBuf::from(path));
                    }
                }

                ui.separator();

                if self.session.is_open() {
                    ui.colored_label(egui::Color32::LIGHT_GREEN, "● Connected");
                } else {
                    ui.weak("● Not connected");
                }

                ui.with_layout(
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        ui.button("⚙").on_hover_text("Studio settings");
                        ui.button("◫  Split editor")
                            .on_hover_text("Split view is a future enhancement");
                        if ui.button("＋  New query").clicked() {
                            self.sql.clear();
                            self.query_results = None;
                            self.active_view = WorkspaceView::Query;
                        }
                    },
                );
            });
        });

        egui::TopBottomPanel::bottom("status_bar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                if self.session.is_open() {
                    ui.colored_label(egui::Color32::LIGHT_GREEN, "● Connected");
                } else {
                    ui.weak("● Disconnected");
                }

                ui.separator();
                ui.label(
                    self.session
                    .path()
                    .map(|path| path.display().to_string())
                    .unwrap_or_else(|| "No database open".to_owned()),
                );

                ui.with_layout(
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        ui.weak("RustQL engine");
                        ui.separator();
                        ui.weak("Manual refresh · No polling");
                        ui.separator();
                        ui.label(&self.status);
                    },
                );
            });
        });

        let mut table_selection = None;

        egui::SidePanel::left("explorer")
            .resizable(true)
            .default_width(255.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.heading("EXPLORER");

                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            if self.session.is_open()
                                && ui.small_button("↻").on_hover_text("Refresh object list").clicked()
                            {
                                self.refresh_tables();
                            }
                        },
                    );
                });

                ui.add(
                    egui::TextEdit::singleline(&mut self.filter)
                    .desired_width(f32::INFINITY)
                    .hint_text("⌕  Find an object…"),
                );

                ui.separator();

                if self.session.is_open() {
                    let database_name = self
                        .session
                        .path()
                        .and_then(Path::file_name)
                        .and_then(|name| name.to_str())
                        .unwrap_or("Database");

                    table_selection = crate::explorer::tree::show(
                        ui,
                        database_name,
                        &self.tables,
                        self.selected_table.as_deref(),
                    );
                } else {
                    ui.weak("Open a database to see its objects.");
                }
            });

        if let Some(table) = table_selection {
            self.select_table(table);
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.horizontal(|ui| {
                let table_label = self
                    .selected_table
                    .as_deref()
                    .unwrap_or("Table");

                if ui
                    .selectable_label(self.active_view == WorkspaceView::Table, format!("▤  {table_label}"))
                    .clicked()
                {
                    self.active_view = WorkspaceView::Table;
                }

                if ui
                    .selectable_label(self.active_view == WorkspaceView::Query, "›_  SQL editor")
                    .clicked()
                {
                    self.active_view = WorkspaceView::Query;
                }
            });

            ui.separator();

            match self.active_view {
                WorkspaceView::Table => self.show_table(ui),
                WorkspaceView::Query => {
                    ui.horizontal(|ui| {
                        ui.heading("SQL editor");
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                ui.weak("RustQL");
                                if !self.tables.is_empty() {
                                    ui.label(format!("{} tables loaded", self.tables.len()));
                                }
                            },
                        );
                    });

                    let run_button = crate::sql_editor::editor::show(ui, &mut self.sql);
                    let shortcut = ui.input(|input| {
                        input.modifiers.ctrl && input.key_pressed(egui::Key::Enter)
                    });

                    ui.horizontal(|ui| {
                        if run_button || shortcut {
                            self.execute_sql();
                        } else if ui.button("▶  Run statement").clicked() {
                            self.execute_sql();
                        }
                        ui.weak("Ctrl+Enter to run");
                    });

                    crate::sql_editor::diagnostics::show(
                        ui,
                        self.diagnostic.as_deref(),
                    );

                    ui.separator();
                    ui.heading("Results");
                    self.show_query_results(ui);
                }
            }
        });
    }
}

fn show_selected_row(
    ui: &mut egui::Ui,
    schema: &TableSchema,
    row: &Row,
    row_number: usize,
) {
    ui.separator();
    ui.horizontal(|ui| {
        ui.strong("SELECTED RECORD");
        ui.colored_label(
            egui::Color32::from_rgb(238, 158, 111),
            format!("{} · row {row_number}", schema.name),
        );
    });

    egui::ScrollArea::horizontal().show(ui, |ui| {
        ui.horizontal(|ui| {
            for (column, value) in schema.columns.iter().zip(&row.values) {
                ui.vertical(|ui| {
                    ui.weak(&column.name);
                    ui.label(format_value(value));
                });
            }
        });
    });

    ui.weak("Edit in SQL generates a statement for review; it does not run it automatically.");
}

fn build_update_sql(table: &str, schema: &TableSchema, row: &Row) -> String {
    let assignments = schema
        .columns
        .iter()
        .zip(&row.values)
        .map(|(column, value)| {
            format!("    {} = {}", quote_identifier(&column.name), sql_literal(value))
        })
        .collect::<Vec<_>>()
        .join(",\n");

    let where_clause = schema.primary_key_index
        .and_then(|index| {
            schema.columns.get(index).zip(row.values.get(index))
        })
        .map(|(column, value)| {
            format!(
                "WHERE {} = {}",
                quote_identifier(&column.name),
                sql_literal(value)
            )
        })
        .unwrap_or_else(|| "-- Add a WHERE clause before running this update".to_owned());

    format!(
        "-- Review changes before running.\nUPDATE {}\nSET\n{}\n{};",
        quote_identifier(table),
        assignments,
        where_clause
    )
}

fn quote_identifier(identifier: &str) -> String {
    format!("\"{}\"", identifier.replace('"', "\"\""))
}

fn sql_literal(value: &Value) -> String {
    match value {
        Value::Integer(value) => value.to_string(),
        Value::Bool(value) => value.to_string().to_ascii_uppercase(),
        Value::Null => "NULL".to_owned(),
        Value::Text(value) => format!("'{}'", value.replace('\'', "''")),
    }
}

fn chrono_like_time() -> String {
    // Avoid adding a date/time dependency to the Studio crate.
    format!("{:?}", std::time::SystemTime::now())
}
