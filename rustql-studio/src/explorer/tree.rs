use eframe::egui;

pub fn show(ui: &mut egui::Ui, database_path: &str, tables: &[String], selected: Option<&str>) -> Option<String> {
    let mut clicked = None;
    egui::CollapsingHeader::new(format!("📁 {}", database_path.rsplit(['/', '\\']).next().unwrap_or(database_path)))
        .default_open(true)
        .show(ui, |ui| {
            egui::CollapsingHeader::new(format!("▦ Tables ({})", tables.len()))
                .default_open(true)
                .show(ui, |ui| {
                    if tables.is_empty() {
                        ui.weak("No tables yet");
                    }
                    for table in tables {
                        if ui.selectable_label(selected == Some(table.as_str()), format!("▤ {table}" )).clicked() {
                            clicked = Some(table.clone());
                        }
                    }
                });
        });
    clicked
}
