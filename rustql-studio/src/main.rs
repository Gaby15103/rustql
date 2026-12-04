use eframe::egui;
use rustql::storage::{Database, TableSchema, Value};
use rustql::vm::StatementResult;

#[derive(Default)]
struct RustqlStudioApp {
    database_path: String,
    database: Option<Database>,

    table_names: Vec<String>,
    selected_table: Option<String>,

    sql: String,
    result_columns: Vec<String>,
    result_rows: Vec<Vec<String>>,

    status: String,
}

impl RustqlStudioApp {
    fn open_database(&mut self) {
        let path = self.database_path.trim().to_owned();

        if path.is_empty() {
            self.status = "Enter a database file path first.".to_string();
            return;
        }

        // Close the currently open database before switching files.
        if let Some(mut database) = self.database.take() {
            if let Err(error) = database.close() {
                self.status = format!("Could not close the current database: {error}");
                self.database = Some(database);
                return;
            }
        }

        match Database::open(&path) {
            Ok(database) => {
                self.database = Some(database);
                self.database_path = path.clone();
                self.refresh_tables();
                self.result_columns.clear();
                self.result_rows.clear();
                self.status = format!("Opened {path}");
            }
            Err(error) => {
                self.status = format!("Could not open database: {error}");
            }
        }
    }

    fn refresh_tables(&mut self) {
        self.table_names = self
            .database
            .as_ref()
            .map(Database::table_names)
            .unwrap_or_default();

        if self
            .selected_table
            .as_ref()
            .is_some_and(|selected| !self.table_names.contains(selected))
        {
            self.selected_table = None;
        }

        if self.selected_table.is_none() {
            self.selected_table = self.table_names.first().cloned();
        }
    }

    fn execute_sql(&mut self) {
        let Some(database) = self.database.as_mut() else {
            self.status = "Open a database before running SQL.".to_string();
            return;
        };

        let results = match database.execute(&self.sql) {
            Ok(results) => results,
            Err(error) => {
                self.status = format!("SQL error: {error}");
                return;
            }
        };

        let mut last_query = None;
        let mut commands_run = 0;

        for result in results {
            match result {
                StatementResult::Query(query) => {
                    last_query = Some(query);
                }
                StatementResult::Command { .. } => {
                    commands_run += 1;
                }
            }
        }

        if let Some(query) = last_query {
            self.result_columns = query.columns;
            self.result_rows = query
                .rows
                .into_iter()
                .map(|row| row.values.iter().map(format_value).collect())
                .collect();

            self.status = format!("Query returned {} row(s).", self.result_rows.len());
        } else {
            self.result_columns.clear();
            self.result_rows.clear();
            self.status = format!("Executed {commands_run} command(s).");
        }

        // CREATE TABLE and DROP TABLE can change the object list.
        self.refresh_tables();
    }
}

impl eframe::App for RustqlStudioApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        egui::TopBottomPanel::top("database_toolbar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("Database file:");
                ui.text_edit_singleline(&mut self.database_path);

                if ui.button("Browse...").clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("Database", &["db"])
                        .pick_file()
                    {
                        self.database_path = path.display().to_string();
                        self.open_database(); // Optionally auto-connect on pick
                    }
                }

                if ui.button("New...").clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("Database", &["db"])
                        .set_file_name("database.db")
                        .save_file()
                    {
                        self.database_path = path.display().to_string();
                        self.open_database();
                    }
                }

                if ui.button("Open / create").clicked() {
                    self.open_database();
                }

                if self.database.is_some() {
                    ui.label("Connected");
                } else {
                    ui.label("Not connected");
                }
            });
        });

        egui::TopBottomPanel::bottom("status_bar").show(ctx, |ui| {
            ui.label(&self.status);
        });

        egui::SidePanel::left("database_objects")
            .resizable(true)
            .default_width(220.0)
            .show(ctx, |ui| {
                ui.heading("Tables");
                ui.separator();

                if self.database.is_none() {
                    ui.label("Open a database to browse its tables.");
                } else if self.table_names.is_empty() {
                    ui.label("No tables found.");
                } else {
                    for table_name in &self.table_names {
                        let selected = self.selected_table.as_deref() == Some(table_name);

                        if ui.selectable_label(selected, table_name).clicked() {
                            self.selected_table = Some(table_name.clone());
                        }
                    }
                }
            });

        // Clone the schema so the database borrow ends before drawing the UI.
        let selected_schema: Option<TableSchema> = self
            .database
            .as_ref()
            .and_then(|database| {
                self.selected_table
                .as_deref()
                .and_then(|name| database.table(name))
            })
            .map(|entry| entry.schema.clone());

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("SQL");

            ui.add(
                egui::TextEdit::multiline(&mut self.sql)
                .code_editor()
                .desired_rows(8)
                .hint_text("Enter a SQL statement, for example: SELECT * FROM users"),
            );

            ui.horizontal(|ui| {
                if ui.button("Run").clicked() {
                    self.execute_sql();
                }

                if ui.button("Clear").clicked() {
                    self.sql.clear();
                    self.result_columns.clear();
                    self.result_rows.clear();
                    self.status.clear();
                }

                ui.label("Ctrl+Enter is not wired up yet; use Run.");
            });

            ui.separator();

            if let Some(schema) = selected_schema {
                egui::CollapsingHeader::new(format!("Schema: {}", schema.name))
                    .default_open(true)
                    .show(ui, |ui| {
                        show_schema(ui, &schema);
                    });
            }

            ui.separator();
            ui.heading("Results");

            if self.result_columns.is_empty() {
                ui.label("Run a SELECT query to see rows here.");
            } else {
                egui::ScrollArea::both()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        egui::Grid::new("query_results")
                            .striped(true)
                            .show(ui, |ui| {
                                for column in &self.result_columns {
                                    ui.strong(column);
                                }
                                ui.end_row();

                                for row in &self.result_rows {
                                    for cell in row {
                                        ui.label(cell);
                                    }
                                    ui.end_row();
                                }
                            });
                    });
            }
        });
    }
}

fn show_schema(ui: &mut egui::Ui, schema: &TableSchema) {
    egui::Grid::new("table_schema")
        .striped(true)
        .show(ui, |ui| {
            ui.strong("Column");
            ui.strong("Type");
            ui.strong("Nullable");
            ui.strong("Unique");
            ui.strong("Primary key");
            ui.strong("Foreign key");
            ui.end_row();

            for (index, column) in schema.columns.iter().enumerate() {
                ui.label(&column.name);
                ui.label(format!("{:?}", column.value_type));
                ui.label(if column.nullable { "yes" } else { "no" });
                ui.label(if column.unique { "yes" } else { "no" });
                ui.label(if schema.primary_key_index == Some(index) {
                    "yes"
                } else {
                    "no"
                });

                if let Some(foreign_key) = &column.foreign_key {
                    ui.label(format!(
                        "{}.{}",
                        foreign_key.table, foreign_key.column
                    ));
                } else {
                    ui.label("-");
                }

                ui.end_row();
            }
        });
}

fn format_value(value: &Value) -> String {
    match value {
        Value::Integer(value) => value.to_string(),
        Value::Text(value) => value.clone(),
        Value::Bool(value) => value.to_string(),
        Value::Null => "NULL".to_string(),
    }
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions::default();

    eframe::run_native(
        "RustQL Studio",
        options,
        Box::new(|_creation_context| Ok(Box::new(RustqlStudioApp::default()))),
    )
}
