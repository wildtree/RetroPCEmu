//! Browser front end (WebAssembly). Built with packaging/web/build.sh into a
//! folder that any static web server can serve; see packaging/web/index.html.
#![cfg(target_arch = "wasm32")]

mod app;
mod glue;
mod loader;
mod serial;

use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;

const CANVAS: &str = "emu_canvas";

#[wasm_bindgen(start)]
pub fn start() {
    let _ = eframe::WebLogger::init(log::LevelFilter::Info);
    wasm_bindgen_futures::spawn_local(async {
        glue::setup(CANVAS);
        // a Japanese UI font, when the site provides one
        let font = glue::fetch_bytes("fonts/ui.ttf").await;
        // what this site offers (site.toml next to index.html; none: everything)
        let mut site = match glue::fetch_bytes("site.toml").await {
            None => Ok((emu_modules::SiteConfig::default(), vec![])),
            Some(b) => emu_modules::SiteConfig::parse(&b),
        };
        // machine definitions kept on the site
        let mut site_defs = vec![];
        if let Ok((cfg, notes)) = &mut site {
            for p in cfg.site_paths() {
                match glue::fetch_bytes(&p).await {
                    Some(d) if emu_modules::machine_name(&d).is_some() => site_defs.push((p, d)),
                    Some(_) => notes.push(format!("{}: not a machine definition", p)),
                    None => notes.push(format!("{}: not found", p)),
                }
            }
        }
        let doc = web_sys::window().and_then(|w| w.document());
        let Some(canvas) = doc.as_ref().and_then(|d| d.get_element_by_id(CANVAS)).and_then(|e| e.dyn_into::<web_sys::HtmlCanvasElement>().ok()) else {
            log::error!("no canvas #{}", CANVAS);
            return;
        };
        let r = eframe::WebRunner::new()
            .start(canvas, eframe::WebOptions::default(), Box::new(move |cc| Ok(Box::new(app::WebApp::new(cc, font, site, site_defs)))))
            .await;
        match r {
            Ok(()) => {
                if let Some(el) = doc.as_ref().and_then(|d| d.get_element_by_id("emu_loading")) {
                    el.remove();
                }
            }
            Err(e) => {
                if let Some(el) = doc.as_ref().and_then(|d| d.get_element_by_id("emu_status")) {
                    el.set_text_content(Some(&format!("emu failed to start: {:?}", e)));
                }
            }
        }
    });
}
