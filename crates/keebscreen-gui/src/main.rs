// SPDX-License-Identifier: GPL-2.0-or-later

//! `KeebScreen` desktop and web app. UI only: conversion, dump decoding,
//! export formats and device probes all live in `keebscreen-core`.

// Pixel math between texture sizes, screen points and byte offsets.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

mod app;
mod bootsel;
mod devices;
mod display_link;
mod display_panel;
mod explorer;
mod image_panel;
mod keymap_link;
mod keymap_panel;
mod platform;
mod runner;
#[cfg(target_arch = "wasm32")]
mod webhid;
mod widgets;

#[cfg(not(target_arch = "wasm32"))]
fn main() -> eframe::Result {
    env_logger::init();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("KeebScreen")
            .with_inner_size([1120.0, 720.0])
            .with_min_inner_size([720.0, 480.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native(
        "KeebScreen",
        options,
        Box::new(|cc| Ok(Box::new(app::KeebScreenApp::new(cc)))),
    )
}

#[cfg(target_arch = "wasm32")]
fn main() {
    use wasm_bindgen::JsCast as _;

    eframe::WebLogger::init(log::LevelFilter::Info).ok();
    wasm_bindgen_futures::spawn_local(async {
        let Some(canvas) = web_sys::window()
            .and_then(|w| w.document())
            .and_then(|d| d.get_element_by_id("keebscreen_canvas"))
            .and_then(|e| e.dyn_into::<web_sys::HtmlCanvasElement>().ok())
        else {
            log::error!("canvas #keebscreen_canvas not found");
            return;
        };
        let result = eframe::WebRunner::new()
            .start(
                canvas,
                eframe::WebOptions::default(),
                Box::new(|cc| Ok(Box::new(app::KeebScreenApp::new(cc)))),
            )
            .await;
        if let Err(e) = result {
            log::error!("failed to start KeebScreen: {e:?}");
        }
    });
}
