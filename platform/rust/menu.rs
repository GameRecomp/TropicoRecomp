// SPDX-License-Identifier: MIT
//! The settings menu: opened over the running game (which waits meanwhile) with F12, Start and
//! Back on a gamepad; also shown by the start menu.

use crate::scale::Filter;
use crate::settings::{self, Display};
use crate::ui::{self, egui, tr};

/// What the user chose besides settings.
#[derive(PartialEq, Clone, Copy)]
pub enum Choice {
    None,
    /// Leave the menu.
    Back,
    /// End the game and show the start screen again.
    Launcher,
    Quit,
}

fn resolution_label(d: &Display) -> String {
    let factor = |s: i32| format!("{}", f64::from(s.max(10)) / 10.0);
    match d.game_w {
        // The window's size (the screen's in full screen) by so much.
        -1 | -2 => format!("×{}", factor(d.game_scale)),
        // Only from the environment or the file ("off").
        0 => "-".to_string(),
        w => format!("{w} × {}", d.game_h),
    }
}

fn filter_label(f: Filter) -> &'static str {
    match f {
        Filter::Sharp => tr("Pixel exact", "Pixelgenau"),
        Filter::Smooth => tr("Smooth", "Weich"),
        Filter::Bicubic => "Bicubic",
        Filter::Lanczos => "Lanczos",
        Filter::Xbr => "xBR",
        Filter::Fsr => "AMD FSR 1.0",
        Filter::Scanlines => "Scanlines",
        Filter::Crt => "CRT",
    }
}

const SIZES: [(i32, i32); 7] = [
    (1024, 768),
    (1280, 720),
    (1366, 768),
    (1600, 900),
    (1920, 1080),
    (2560, 1080),
    (2560, 1440),
];

/// The settings; a change is applied and stored.
pub fn settings_rows(ui: &mut egui::Ui) {
    let mut d = crate::display_get();
    let before = d;
    egui::Grid::new("settings")
        .num_columns(2)
        .spacing([24.0, 10.0])
        .show(ui, |ui| {
            ui.label(tr("Full screen", "Vollbild"));
            ui.checkbox(&mut d.fullscreen, "");
            ui.end_row();

            ui.label(tr("Game resolution", "Spielauflösung"));
            egui::ComboBox::from_id_salt("resolution")
                .selected_text(resolution_label(&d))
                .width(220.0)
                .show_ui(ui, |ui| {
                    let mut choose = |ui: &mut egui::Ui, w: i32, h: i32, scale: i32| {
                        let entry = Display {
                            game_w: w,
                            game_h: h,
                            game_scale: scale,
                            ..d
                        };
                        let selected =
                            d.game_w == w && d.game_h == h && (w >= 0 || d.game_scale == scale);
                        if ui
                            .selectable_label(selected, resolution_label(&entry))
                            .clicked()
                        {
                            d = entry;
                        }
                    };
                    for scale in [10, 15, 20, 25, 30] {
                        choose(ui, -1, -1, scale);
                    }
                    for (w, h) in SIZES {
                        choose(ui, w, h, 10);
                    }
                });
            ui.end_row();

            ui.label(tr("Interface size", "Größe der Bedienung"));
            ui.horizontal(|ui| {
                for size in [100, 90, 80, 70, 60, 50] {
                    ui.selectable_value(&mut d.interface, size, format!("{size} %"));
                }
            });
            ui.end_row();

            ui.label(tr("Panel in two parts", "Geteilte Leiste"));
            ui.horizontal(|ui| {
                ui.checkbox(&mut d.split_hud, "");
                ui.weak(tr(
                    "in Tropico always below 100 %",
                    "in Tropico unter 100 % immer",
                ));
            });
            ui.end_row();

            ui.label(tr("Scaling", "Skalierung"));
            egui::ComboBox::from_id_salt("filter")
                .selected_text(filter_label(d.filter))
                .width(220.0)
                .height(460.0)
                .show_ui(ui, |ui| {
                    for f in Filter::ALL
                        .into_iter()
                        .filter(|f| f.by_card() || crate::video::filters_available())
                    {
                        ui.selectable_value(&mut d.filter, f, filter_label(f));
                    }
                });
            ui.end_row();

            ui.label(tr("Frames per second", "Bilder pro Sekunde"));
            ui.horizontal(|ui| {
                for fps in [30, 60, 120] {
                    ui.selectable_value(&mut d.max_fps, fps, fps.to_string());
                }
                ui.selectable_value(&mut d.max_fps, 0, tr("No limit", "Unbegrenzt"));
            });
            ui.end_row();

            ui.label(tr("Frame rate display", "FPS-Anzeige"));
            ui.horizontal(|ui| {
                ui.selectable_value(&mut d.overlay, 0, tr("Off", "Aus"));
                ui.selectable_value(&mut d.overlay, 1, "FPS");
                ui.selectable_value(&mut d.overlay, 2, tr("Extended", "Erweitert"));
            });
            ui.end_row();

            ui.label(tr("System mouse pointer", "Mauszeiger des Systems"));
            ui.checkbox(&mut d.hardware_cursor, "");
            ui.end_row();

            ui.label(tr("Pointer size", "Zeigergröße"));
            ui.add_enabled_ui(d.hardware_cursor, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(
                        &mut d.cursor_size,
                        0,
                        tr("Like the picture", "Wie das Bild"),
                    );
                    for n in 1..=crate::video::largest_pointer() {
                        ui.selectable_value(&mut d.cursor_size, n, format!("{n}×"));
                    }
                });
            });
            ui.end_row();

            ui.label(tr("Skip intro and logos", "Intro und Logos überspringen"));
            ui.horizontal(|ui| {
                ui.checkbox(&mut d.skip_intro, "");
                ui.weak(tr("from the next start", "ab dem nächsten Start"));
            });
            ui.end_row();

            ui.label(tr("Screenshot", "Bildschirmfoto"));
            ui.weak(tr("Print or F11 key (PNG)", "Taste Druck oder F11 (PNG)"));
            ui.end_row();

            ui.label(tr("Gamepad", "Gamepad"));
            ui.checkbox(&mut d.gamepad, "");
            ui.end_row();
        });
    if d != before {
        settings::change(&d);
        // The window has changed coordinates for the new settings; the menu keeps its own.
        crate::video::frame_coordinates(false);
    }
}

fn contents(ctx: &egui::Context) -> Choice {
    let mut choice = Choice::None;
    egui::Window::new(tr("Settings", "Einstellungen"))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            settings_rows(ui);
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button(tr("Continue", "Weiter")).clicked() {
                    choice = Choice::Back;
                }
                // A phone's program cannot start itself again.
                if !cfg!(target_os = "android")
                    && ui
                        .button(tr("Back to launcher", "Zurück zum Launcher"))
                        .clicked()
                {
                    choice = Choice::Launcher;
                }
                if ui.button(tr("Quit game", "Spiel beenden")).clicked() {
                    choice = Choice::Quit;
                }
            });
            ui.small(tr(
                "Some settings apply when the game next changes its screen.",
                "Manches gilt erst, wenn das Spiel das nächste Mal sein Bild umstellt.",
            ));
        });
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        choice = Choice::Back;
    }
    choice
}

/// Show the menu over the game until it is left.
pub fn open() -> Choice {
    let mut choice = Choice::None;
    let end = ui::run(true, |ctx| {
        choice = contents(ctx);
        choice != Choice::None
    });
    if end == ui::End::Quit {
        choice = Choice::Quit;
    }
    choice
}
