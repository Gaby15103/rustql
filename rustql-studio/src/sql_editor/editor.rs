use eframe::egui;

pub fn show(ui: &mut egui::Ui, sql: &mut String) -> bool {
    ui.add(
        egui::TextEdit::multiline(sql)
        .code_editor()
        .desired_rows(7)
        .desired_width(f32::INFINITY)
        .hint_text("SELECT * FROM users;"),
    );
    ui.button("▶ Run (Ctrl+Enter)").clicked()
}
