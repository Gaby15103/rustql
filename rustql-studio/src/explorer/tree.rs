use eframe::egui;

pub fn show(
    ui: &mut egui::Ui,
    database_name: &str,
    tables: &[String],
    selected_table: Option<&str>,
) -> Option<String> {
    let mut selected = None;

    egui::CollapsingHeader::new(format!("▣  {database_name}"))
        .default_open(true)
        .show(ui, |ui| {
            egui::CollapsingHeader::new(format!("▦  Tables ({})", tables.len()))
                .default_open(true)
                .show(ui, |ui| {
                    if tables.is_empty() {
                        ui.weak("No tables");
                    }

                    for table in tables {
                        let is_selected = selected_table == Some(table.as_str());

                        egui::CollapsingHeader::new(format!("▤  {table}"))
                            .id_salt(("table", table))
                            .default_open(is_selected)
                            .show(ui, |ui| {
                                if ui
                                    .selectable_label(is_selected, "▤  Browse data")
                                    .clicked()
                                {
                                    selected = Some(table.clone());
                                }

                                for section in ["Columns", "Keys", "Indexes"] {
                                    egui::CollapsingHeader::new(section)
                                        .id_salt((table, section))
                                        .show(ui, |ui| {
                                            if section == "Columns" && is_selected {
                                                ui.weak("See the schema panel for column details.");
                                            } else {
                                                ui.weak("No metadata available yet.");
                                            }
                                        });
                                }
                            });

                        if ui
                            .selectable_label(is_selected, format!("    {table}"))
                            .clicked()
                        {
                            selected = Some(table.clone());
                        }
                    }
                });

            egui::CollapsingHeader::new("◫  Views")
                .show(ui, |ui| ui.weak("Views are not supported yet."));

            egui::CollapsingHeader::new("ƒ  Internal functions")
                .show(ui, |ui| ui.weak("Function browsing can be added when RustQL exposes functions."));
        });

    selected
}
