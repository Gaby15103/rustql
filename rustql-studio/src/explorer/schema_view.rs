use eframe::egui;
use rustql::storage::TableSchema;

pub fn show(ui: &mut egui::Ui, schema: &TableSchema) {
    egui::ScrollArea::horizontal().show(ui, |ui| {
        egui::Grid::new(("schema", &schema.name))
            .striped(true)
            .min_col_width(70.0)
            .show(ui, |ui| {
                for heading in [
                    "Column",
                    "Type",
                    "Nullable",
                    "Unique",
                    "Primary key",
                    "Foreign key",
                ] {
                    ui.strong(heading);
                }
                ui.end_row();

                for (index, column) in schema.columns.iter().enumerate() {
                    let data_type = match column.max_length {
                        Some(max_length) => {
                            format!("{:?}({max_length})", column.value_type)
                        }
                        None => format!("{:?}", column.value_type),
                    };

                    ui.label(&column.name);
                    ui.label(data_type);
                    ui.label(if column.nullable { "Yes" } else { "No" });
                    ui.label(if column.unique { "Yes" } else { "No" });
                    ui.label(if schema.primary_key_index == Some(index) {
                        "Yes"
                    } else {
                        "No"
                    });

                    ui.label(column.foreign_key.as_ref().map_or_else(
                        || "—".to_owned(),
                        |key| format!("{}.{}", key.table, key.column),
                    ));

                    ui.end_row();
                }
            });
    });
}
