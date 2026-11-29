// SPDX-License-Identifier: GPL-2.0-or-later

//! Keymap section: the physical layout from the keyboard's own definition,
//! one tab per layer, readable labels (QMK name and value on hover), pressed
//! keys from the key tester and the active layer from the display module.
//! Read-only: editing comes in phase 3.

use egui::{FontId, Pos2, RichText, Sense, Shape, Stroke, Ui, pos2, vec2};
use keebscreen_core::via::definition::bounds;
use keebscreen_core::via::keycodes::Kind;

use crate::image_panel::status_line;
use crate::keymap_link::KeymapLink;
use crate::widgets::{self, Tone, badge};

/// Largest key size in points.
const MAX_UNIT: f32 = 64.0;
/// Gap between keys, in points.
const GAP: f32 = 4.0;

#[derive(Default)]
pub struct KeymapPanel {
    layer: u8,
}

impl KeymapPanel {
    pub fn ui(&mut self, ui: &mut Ui, link: &mut KeymapLink) {
        ui.heading("Keymap");
        widgets::notice(ui, "Read-only — editing comes in phase 3.");
        ui.add_space(6.0);
        let Some(target) = link.target().cloned() else {
            ui.label("No connected keyboard answers VIA and Vial.");
            return;
        };
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(&target.name).strong().size(16.0));
            if let Some(v) = target.caps.via_protocol {
                badge(ui, &format!("VIA v{v}"), Tone::Good);
            }
            if let Some(id) = &target.caps.vial {
                badge(ui, &format!("Vial v{}", id.protocol), Tone::Good)
                    .on_hover_text(format!("Keyboard UID {}", id.uid_hex()));
                if id.protocol != 6 {
                    badge(ui, "keycode names may be wrong", Tone::Warn).on_hover_text(
                        "Keycode names come from Vial protocol 6 (QMK keycodes 0.0.7)",
                    );
                }
            }
        });
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!link.is_busy(), egui::Button::new("⟳ Reload"))
                .on_hover_text("Read the keymap from the keyboard again")
                .clicked()
            {
                link.load(ui.ctx());
            }
            let blocker = link.tester_blocker();
            let loaded = link.snapshot.is_some();
            let check = ui.add_enabled(
                loaded && blocker.is_none(),
                egui::Checkbox::new(&mut link.tester, "Key tester"),
            );
            match blocker {
                Some(why) => {
                    check.on_disabled_hover_text(why);
                }
                None => {
                    check.on_hover_text("Highlight the keys you press (reads the matrix)");
                }
            }
            if !link.tester {
                link.pressed = None;
            }
        });
        if let Some(p) = link.progress() {
            ui.add(egui::ProgressBar::new(p).show_percentage());
        }
        if let Some(status) = &link.status {
            status_line(ui, status);
        }
        let Some(snap) = &link.snapshot else { return };
        if self.layer >= snap.keymap.layers {
            self.layer = 0;
        }
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            for l in 0..snap.keymap.layers {
                let mut text = format!("Layer {l}");
                if link.active_layer == Some(l) {
                    text.push_str(" (active)");
                }
                let tab = ui.selectable_label(self.layer == l, text);
                let tab = if link.active_layer == Some(l) {
                    tab.on_hover_text(concat!(
                        "Active on the keyboard right now: the highest active layer, ",
                        "counting the default layer set with DF(n)",
                    ))
                } else {
                    tab
                };
                if tab.clicked() {
                    self.layer = l;
                }
            }
        });
        if link.active_layer.is_none() {
            ui.label(
                RichText::new(
                    "The active layer shows here with the KeebScreen module 0.3 or newer.",
                )
                .weak()
                .small(),
            );
        }
        ui.add_space(6.0);
        self.keyboard(ui, link);
    }

    fn keyboard(&self, ui: &mut Ui, link: &KeymapLink) {
        let Some(snap) = &link.snapshot else { return };
        let keys = snap.visible_keys();
        if keys.is_empty() {
            ui.label("The definition has no keys.");
            return;
        }
        let (x0, y0, x1, y1) = bounds(&keys);
        let unit = (ui.available_width() / (x1 - x0)).clamp(28.0, MAX_UNIT);
        let size = vec2((x1 - x0) * unit, (y1 - y0) * unit);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let to_screen = |(x, y): (f32, f32)| -> Pos2 {
            pos2(rect.min.x + (x - x0) * unit, rect.min.y + (y - y0) * unit)
        };
        let visuals = ui.visuals().clone();
        for key in &keys {
            let kc = snap.keymap.key(self.layer, key.row, key.col);
            let pressed = link
                .pressed
                .as_ref()
                .and_then(|p| {
                    p.get(usize::from(key.row))?
                        .get(usize::from(key.col))
                        .copied()
                })
                .unwrap_or(false);
            // Shrink each key towards its centre to leave a gap.
            let (cx, cy) = key.center();
            let inset = |(x, y): (f32, f32)| {
                let (dx, dy) = (x - cx, y - cy);
                let len = (dx * dx + dy * dy).sqrt().max(f32::EPSILON);
                let k = 1.0 - (GAP / 2.0 * std::f32::consts::SQRT_2) / (len * unit);
                to_screen((cx + dx * k, cy + dy * k))
            };
            let points: Vec<Pos2> = key.corners().iter().map(|&p| inset(p)).collect();
            let fill = if pressed {
                visuals.selection.bg_fill
            } else {
                match kc.kind {
                    Kind::Layer => visuals.widgets.active.weak_bg_fill,
                    Kind::Transparent | Kind::None => visuals.extreme_bg_color,
                    _ => visuals.widgets.inactive.weak_bg_fill,
                }
            };
            let stroke = Stroke::new(1.0, visuals.widgets.noninteractive.bg_stroke.color);
            ui.painter()
                .add(Shape::convex_polygon(points.clone(), fill, stroke));
            let text_color = match kc.kind {
                Kind::Transparent | Kind::None | Kind::Unknown => visuals.weak_text_color(),
                _ if pressed => visuals.selection.stroke.color,
                _ => visuals.text_color(),
            };
            let lines = kc.label.lines().count().max(1) as f32;
            let font = FontId::proportional((unit * 0.26 / lines.sqrt()).clamp(9.0, 15.0));
            let center = to_screen((cx, cy));
            ui.painter().text(
                center,
                egui::Align2::CENTER_CENTER,
                &kc.label,
                font,
                text_color,
            );
            let hit = egui::Rect::from_points(&points);
            let id = ui.scope_id().with(("key", key.row, key.col));
            ui.interact(hit, id, Sense::hover()).on_hover_ui(|ui| {
                ui.label(RichText::new(&kc.name).monospace().strong());
                ui.label(format!("{} · matrix {},{}", kc.hex(), key.row, key.col));
                if kc.kind == Kind::Transparent {
                    ui.label("Transparent: the key of the next active layer below");
                }
            });
        }
        ui.add_space(4.0);
        ui.label(
            RichText::new(format!(
                "{} keys · hover a key for its QMK name and value",
                keys.len()
            ))
            .weak()
            .small(),
        );
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use keebscreen_core::device::Capabilities;
    use keebscreen_core::transport::HidInterfaceInfo;
    use keebscreen_core::via::definition::Definition;
    use keebscreen_core::via::keymap::{Keymap, KeymapSnapshot};

    use super::*;
    use crate::keymap_link::KeymapTarget;

    #[test]
    fn renders_a_keymap() {
        let json = r#"{"name":"Pad","matrix":{"rows":1,"cols":3},"layouts":{"keymap":[
            ["0,0",{"w":2},"0,1"],[{"r":10,"rx":1,"ry":1},"0,2"]]}}"#;
        let buffer: Vec<u8> = [0x0004u16, 0x5221, 0x0001, 0x412C, 0x0000, 0x0104]
            .iter()
            .flat_map(|c| c.to_be_bytes())
            .collect();
        let mut link = KeymapLink::default();
        link.set_target(Some(KeymapTarget {
            name: "Pad".into(),
            handle: HidInterfaceInfo {
                path: "test".into(),
                vendor_id: 0xFEED,
                product_id: 1,
                usage_page: 0xFF60,
                usage: 0x61,
                manufacturer: None,
                product: None,
                serial_number: None,
            },
            caps: Capabilities::default(),
        }));
        link.snapshot = Some(KeymapSnapshot {
            definition: Definition::from_json(json).unwrap(),
            keymap: Keymap::from_buffer(2, 1, 3, &buffer).unwrap(),
            layout_options: 0,
            unlock: None,
        });
        link.pressed = Some(vec![vec![true, false, false]]);
        link.active_layer = Some(1);
        let mut panel = KeymapPanel { layer: 5 };
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| panel.ui(ui, &mut link));
        out.textures_delta.clear();
        assert_eq!(panel.layer, 0);
    }
}
