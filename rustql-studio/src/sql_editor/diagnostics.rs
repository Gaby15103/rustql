use eframe::egui;

pub fn show(ui: &mut egui::Ui, diagnostic: Option<&str>) {
    if let Some(message) = diagnostic {
        ui.colored_label(
            egui::Color32::LIGHT_RED,
            format!("SQL error: {message}"),
        );
    }
}
