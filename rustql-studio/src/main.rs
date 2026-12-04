mod app;
mod connection;
mod data_grid;
mod explorer;
mod sql_editor;

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions::default();
    eframe::run_native(
        "RustQL Studio",
        options,
        Box::new(|_creation_context| Ok(Box::new(app::RustqlStudioApp::default()))),
    )
}
