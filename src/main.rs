use eframe::NativeOptions;
use egui::Vec2;
use liquid_book::app::LiquidBookApp;

fn main() -> eframe::Result<()> {
    let native_options = NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size(Vec2::new(1200.0, 800.0))
            .with_min_inner_size(Vec2::new(800.0, 600.0))
            .with_title("Liquid Book — Movie Comic Builder"),
        ..Default::default()
    };

    eframe::run_native(
        "Liquid Book",
        native_options,
        Box::new(|cc| Ok(Box::new(LiquidBookApp::new(cc)))),
    )
}
