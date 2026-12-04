use eframe::egui;
use rustql::storage::{Row, TableSchema};

pub fn show(ui: &mut egui::Ui, schema: &TableSchema, rows: &[Row]) {
    if schema.columns.is_empty() {
        ui.weak("This table has no columns.");
        return;
    }
    egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
        egui::Grid::new("table_data_grid").striped(true).min_col_width(90.0).show(ui, |ui| {
            for column in &schema.columns {
                let dtype = column.max_length.map_or_else(
                    || format!("{:?}", column.value_type),
                    |length| format!("{:?}({length})", column.value_type),
                );
                ui.vertical(|ui| {
                    ui.strong(&column.name);
                    ui.small(dtype);
                });
            }
            ui.end_row();
            for row in rows {
                for value in &row.values {
                    let text = crate::connection::session::format_value(value);
                    if matches!(value, rustql::storage::Value::Null) {
                        ui.weak(text);
                    } else {
                        ui.label(text);
                    }
                }
                ui.end_row();
            }
        });
    });
}
