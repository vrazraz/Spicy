pub mod app;
mod dial;
pub mod sunburst;

pub use app::SpicyApp;

pub(crate) fn app_icon() -> egui::IconData {
    eframe::icon_data::from_png_bytes(include_bytes!("../../assets/spicy.png"))
        .expect("Invalid application icon in assets/spicy.png")
}

#[test]
fn app_icon_has_a_transparent_background_and_visible_artwork() {
    let icon = app_icon();
    assert_eq!((icon.width, icon.height), (128, 128));
    assert_eq!(icon.rgba.len(), 128 * 128 * 4);
    assert!(icon.rgba.chunks_exact(4).any(|pixel| pixel[3] == 0));
    assert!(icon.rgba.chunks_exact(4).any(|pixel| pixel[3] > 0));
}
