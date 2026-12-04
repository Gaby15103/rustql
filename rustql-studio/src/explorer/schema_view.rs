use eframe::egui;
use rustql::storage::TableSchema;

pub fn show(ui: &mut egui::Ui, schema: &TableSchema) {
    egui::Grid::new("schema_columns")
        .striped(true)
        .min_col_width(64.0)
        .show(ui, |ui| {
            for heading in ["Column", "Type", "Nullable", "Unique", "Primary key", "Foreign key"] {
                ui.strong(heading);
            }
            ui.end_row();

            for (index, column) in schema.columns.iter().enumerate() {
                let mut data_type = format!("{:?}", column.value_type);
                if let Some(max) = column.max_length {
                    data_type.push_str(&format!("({max})"));
                }
                ui.label(&column.name);
                ui.label(data_type);
                ui.label(if column.nullable { "Yes" } else { "No" });
                ui.label(if column.unique { "Yes" } else { "No" });
                ui.label(if schema.primary_key_index == Some(index) { "Yes" } else { "No" });
                ui.label(column.foreign_key.as_ref().map_or_else(
                    || "—".to_owned(),
                    |key| format!("{}.{}", key.table, key.column),
                ));
                ui.end_row();
            }
        });
}
