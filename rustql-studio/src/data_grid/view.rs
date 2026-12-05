use eframe::egui;
use rustql::storage::{Row, TableSchema, Value};

use crate::connection::session::format_value;

pub fn show(
    ui: &mut egui::Ui,
    schema: &TableSchema,
    rows: &[Row],
    selected_row: Option<usize>,
    filter: &str,
) -> Option<usize> {
    let mut clicked_row = None;

    egui::ScrollArea::both()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Grid::new(("table-data", &schema.name))
                .striped(true)
                .min_col_width(85.0)
                .show(ui, |ui| {
                    ui.weak("#");

                    for column in &schema.columns {
                        ui.vertical(|ui| {
                            ui.strong(&column.name);
                            let data_type = column.max_length.map_or_else(
                                || format!("{:?}", column.value_type),
                                |max| format!("{:?}({max})", column.value_type),
                            );
                            ui.small(data_type);
                        });
                    }
                    ui.end_row();

                    for (row_index, row) in rows.iter().enumerate() {
                        let matches_filter = filter.trim().is_empty()
                            || row.values.iter().any(|value| {
                                format_value(value)
                                .to_ascii_lowercase()
                                .contains(&filter.trim().to_ascii_lowercase())
                            });

                        if !matches_filter {
                            continue;
                        }

                        let selected = selected_row == Some(row_index);
                        let row_number = ui.selectable_label(
                            selected,
                            (row_index + 1).to_string(),
                        );

                        if row_number.clicked() {
                            clicked_row = Some(row_index);
                        }

                        for value in &row.values {
                            let text = format_value(value);
                            let response = match value {
                                Value::Null => ui.weak(text),
                                _ => ui.selectable_label(selected, text),
                            };

                            if response.clicked() {
                                clicked_row = Some(row_index);
                            }
                        }

                        ui.end_row();
                    }
                });
        });

    clicked_row
}
