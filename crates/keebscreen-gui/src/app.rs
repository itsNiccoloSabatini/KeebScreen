// SPDX-License-Identifier: GPL-2.0-or-later

//! Window layout: sidebar with the sections, global drag & drop, theme.

use egui::{RichText, Ui};

use crate::devices::DevicesPanel;
use crate::display_link::DisplayLink;
use crate::display_panel::DisplayPanel;
use crate::explorer::ExplorerPanel;
use crate::image_panel::{IMAGE_EXTENSIONS, ImagePanel};
use crate::platform;

const ROADMAP_URL: &str =
    "https://github.com/itsNiccoloSabatini/KeebScreen/blob/main/docs/roadmap.md";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Devices,
    Image,
    Explorer,
    Display,
    Keymap,
}

impl Section {
    const ALL: [Self; 5] = [
        Self::Devices,
        Self::Image,
        Self::Explorer,
        Self::Display,
        Self::Keymap,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Devices => "🔌  Devices",
            Self::Image => "🖼  Image",
            Self::Explorer => "🔍  Firmware explorer",
            Self::Display => "🖥  Display",
            Self::Keymap => "⌨  Keymap",
        }
    }

    /// Sections that need something not available (yet): Display needs a
    /// keyboard with the KeebScreen module, Keymap is phase 2.
    fn available(self, link: &DisplayLink) -> bool {
        match self {
            Self::Display => link.target().is_some(),
            Self::Keymap => false,
            _ => true,
        }
    }
}

pub struct KeebScreenApp {
    section: Section,
    devices: DevicesPanel,
    image: ImagePanel,
    explorer: ExplorerPanel,
    display: DisplayLink,
    display_panel: DisplayPanel,
}

impl KeebScreenApp {
    pub fn new(_cc: &eframe::CreationContext<'_>) -> Self {
        Self {
            section: Section::Devices,
            devices: DevicesPanel::default(),
            image: ImagePanel::default(),
            explorer: ExplorerPanel::default(),
            display: DisplayLink::default(),
            display_panel: DisplayPanel::default(),
        }
    }

    /// Routes a dropped file: dumps to the explorer, images to the image
    /// section, otherwise whatever section is open.
    fn handle_drops(&mut self, ui: &Ui) {
        let Some(file) = ui.ctx().input(|i| i.raw.dropped_files.first().cloned()) else {
            return;
        };
        let name = file.path().to_string_lossy().into_owned();
        let ext = platform::extension(&name);
        let to_image = if IMAGE_EXTENSIONS.contains(&ext.as_str()) {
            true
        } else if matches!(ext.as_str(), "bin" | "img") {
            false
        } else {
            self.section != Section::Explorer
        };
        if to_image {
            self.section = Section::Image;
            platform::read_dropped(ui.ctx(), file, &self.image.inbox);
        } else {
            self.section = Section::Explorer;
            platform::read_dropped(ui.ctx(), file, &self.explorer.inbox);
        }
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("KeebScreen").strong().size(20.0));
        });
        ui.label(
            RichText::new(concat!("v", env!("CARGO_PKG_VERSION")))
                .weak()
                .small(),
        );
        ui.add_space(12.0);
        for section in Section::ALL {
            let text = if section.available(&self.display) {
                RichText::new(section.label())
            } else {
                RichText::new(section.label()).weak()
            };
            let selected = self.section == section;
            if ui
                .add_sized(
                    [ui.available_width(), 28.0],
                    egui::Button::selectable(selected, text),
                )
                .clicked()
            {
                self.section = section;
            }
        }
        ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
            ui.add_space(8.0);
            egui::widgets::global_theme_preference_buttons(ui);
            ui.label(RichText::new("Theme").weak().small());
        });
    }
}

impl eframe::App for KeebScreenApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.handle_drops(ui);
        self.display.poll(ui.ctx());

        egui::Panel::left("sidebar")
            .resizable(false)
            .exact_size(200.0)
            .show(ui, |ui| self.sidebar(ui));

        egui::CentralPanel::default_margins().show(ui, |ui| match self.section {
            Section::Devices => self.devices.ui(ui),
            Section::Image => self.image.ui(ui, &mut self.display),
            Section::Explorer => self.explorer.ui(ui),
            Section::Display if self.display.target().is_some() => {
                self.display_panel
                    .ui(ui, &mut self.display, &mut self.image);
            }
            Section::Display => unavailable(
                ui,
                "Display",
                concat!(
                    "Showing images on the keyboard needs the KeebScreen firmware module. ",
                    "No connected device reports it yet: plug the keyboard in and refresh ",
                    "(or connect, in the browser) in the Devices section.",
                ),
            ),
            Section::Keymap => unavailable(
                ui,
                "Keymap",
                "Reading and editing the keymap over VIA/Vial is planned for phase 2 of the roadmap.",
            ),
        });

        if self.devices.take_scan_update() {
            self.display.set_target(self.devices.display_target());
        }
        if let Some(dump) = self.devices.take_explorer_file() {
            self.explorer.load(dump);
            self.section = Section::Explorer;
        }
    }
}

fn unavailable(ui: &mut Ui, title: &str, why: &str) {
    ui.heading(title);
    ui.add_space(8.0);
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.set_width(ui.available_width().min(560.0));
        ui.label(RichText::new("Not available yet").strong());
        ui.label(why);
        ui.add_space(4.0);
        ui.hyperlink_to("Roadmap (docs/roadmap.md)", ROADMAP_URL);
    });
}

#[cfg(test)]
mod tests {
    use egui::{FontFamily, FontId};

    /// Every non-ASCII character in the GUI sources must have a glyph in
    /// egui's bundled fonts, or it renders as an empty box.
    #[test]
    fn all_ui_glyphs_are_covered() {
        const SOURCES: &[&str] = &[
            include_str!("app.rs"),
            include_str!("bootsel.rs"),
            include_str!("devices.rs"),
            include_str!("display_link.rs"),
            include_str!("display_panel.rs"),
            include_str!("explorer.rs"),
            include_str!("image_panel.rs"),
            include_str!("main.rs"),
            include_str!("platform.rs"),
            include_str!("webhid.rs"),
            include_str!("widgets.rs"),
        ];
        let ctx = egui::Context::default();
        ctx.run_ui(egui::RawInput::default(), |_| {})
            .textures_delta
            .clear();
        let missing: Vec<char> = ctx.fonts_mut(|fonts| {
            let mut chars: Vec<char> = SOURCES
                .iter()
                .flat_map(|s| s.chars())
                .filter(|c| !c.is_ascii())
                .collect();
            chars.sort_unstable();
            chars.dedup();
            chars
                .into_iter()
                .filter(|&c| {
                    let proportional = FontId::new(14.0, FontFamily::Proportional);
                    let monospace = FontId::new(14.0, FontFamily::Monospace);
                    !fonts.has_glyph(&proportional, c) || !fonts.has_glyph(&monospace, c)
                })
                .collect()
        });
        assert!(missing.is_empty(), "no glyph for {missing:?}");
    }
}
