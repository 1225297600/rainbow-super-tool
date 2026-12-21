#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod fonts;
mod worker;

use eframe::egui;

fn main() -> eframe::Result {
    rainbow_core::i18n::apply_env();
    {
        let st = rainbow_core::settings::load();
        st.apply_proxy_env();
        st.apply_lang();
    }
    // First run: seed the default (bundled) plugins into the data dir.
    rainbow_core::plugin::manager::ensure_bundled("gui");

    let title = if rainbow_core::i18n::is_zh() {
        format!(
            "{} v{} — 彩虹超级工具箱",
            rainbow_core::version::APP_NAME,
            rainbow_core::version::VERSION
        )
    } else {
        format!(
            "{} v{} — Rainbow Super Tool",
            rainbow_core::version::APP_NAME,
            rainbow_core::version::VERSION
        )
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1180.0, 760.0])
            .with_min_inner_size([900.0, 560.0])
            .with_title(title),
        ..Default::default()
    };
    eframe::run_native(
        "rainbow-super-tool",
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_visuals(egui::Visuals::dark());
            let font = fonts::install(&cc.egui_ctx);
            if let Some(err) = font.error {
                eprintln!("{err}");
            }
            Ok(Box::new(app::App::new(cc)))
        }),
    )
}
