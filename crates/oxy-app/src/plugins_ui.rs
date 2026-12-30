//! Installing a plugin from a file, with what it can reach spelled out before
//! anything of it runs, and Settings > Plugins.

use crate::editor::Editor;
use crate::panel_kit::{FitScreen, caption, cells, note};
use crate::plugins::PYTHON;
use crate::wasm_plugins::{capability_list, remove_button};
use egui::{Color32, RichText, Ui};
use oxy_plugin::addon::{AddonInfo, AddonKind};
use std::path::{Path, PathBuf};

pub(crate) const INSTALL_TIP: &str = "Pick a plugin file (.oxyaddon). You see what it can do before it is installed.";

/// A plugin file the user picked or opened, waiting for their answer.
#[derive(Debug, Clone)]
pub(crate) enum Review {
    /// Checked, not installed; nothing of it has run.
    Ask { path: PathBuf, info: AddonInfo, update: bool },
    /// Can't be installed, and why.
    Refused { file: String, why: String },
    /// Installed; `slot` is its place in the in-app plugins.
    Done { name: String, slot: Option<usize> },
}

/// A plugin file, also when a mail or files app named it `.zip`, which is what it is.
pub(crate) fn is_plugin_file(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(oxy_plugin::addon::EXTENSION) || e.eq_ignore_ascii_case("zip"))
}

impl Editor {
    /// Look at the plugin file at `path` and ask before installing it.
    pub fn review_addon(&mut self, path: &Path) {
        let Some(dir) = crate::plugins::plugins_dir() else {
            self.status = "No plugins folder on this system".into();
            return;
        };
        self.review_addon_for(path, &dir);
    }

    pub(crate) fn review_addon_for(&mut self, path: &Path, dir: &Path) {
        let file = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let checked = std::fs::read(path)
            .map_err(|e| format!("The file can't be read: {e}"))
            .and_then(|bytes| oxy_plugin::addon::inspect(&bytes));
        self.addon_review = Some(match checked {
            Ok((info, _)) if info.kind == AddonKind::Python && !PYTHON => Review::Refused {
                file,
                why: "It is a Python plugin. Those need Python on a computer, so they run in Meadow Sculpt on Windows, macOS or Linux, not on Android. In-app plugins work here.".into(),
            },
            Ok((info, _)) => {
                let update = dir.join(&info.id).exists();
                Review::Ask { path: path.to_path_buf(), info, update }
            }
            // Not even an archive: how that shows inside means nothing to anyone.
            Err(why) if why.contains("not a valid add-on archive") => {
                Review::Refused { file, why: "This file isn't a plugin, or it is damaged.".into() }
            }
            Err(why) => Review::Refused { file, why },
        });
    }

    fn install_reviewed(&mut self, path: &Path, name: &str) {
        if self.wasm_plugins.iter().any(|p| p.plugin.is_none()) {
            self.status = "Wait for the running plugin to finish, then install".into();
            return;
        }
        let Some(dir) = crate::plugins::plugins_dir() else { return };
        self.install_addon_into(path, &dir);
        self.addon_review = Some(if self.status.starts_with("Installed") {
            let slot = self.wasm_plugins.iter().position(|p| p.name == name);
            Review::Done { name: name.to_owned(), slot }
        } else {
            Review::Refused { file: name.to_owned(), why: self.status.clone() }
        });
    }
}

/// The question, and what came of it.
pub(crate) fn review_window(ctx: &egui::Context, ed: &mut Editor) {
    let Some(review) = ed.addon_review.clone() else { return };
    let title = match &review {
        Review::Ask { update: true, .. } => "Update this plugin?",
        Review::Ask { .. } => "Install this plugin?",
        Review::Refused { .. } => "This plugin can't be installed",
        Review::Done { .. } => "Plugin installed",
    };
    let mut close = false;
    egui::Window::new(title)
        .id(egui::Id::unique("addon_review"))
        .collapsible(false)
        .resizable(false)
        .default_width(400.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .fit_screen(ctx)
        // The question can be long; an answer fits as it is.
        .vscroll(matches!(review, Review::Ask { .. }))
        .show(ctx, |ui| {
            ui.set_width(ui.available_width().min(400.0));
            match &review {
                Review::Ask { path, info, .. } => {
                    ask(ui, info);
                    ui.add_space(6.0);
                    let mut install = false;
                    cells(ui, 2, |c| {
                        close = c.button(true, "Cancel", "Leave everything as it is");
                        install = c.button(true, "Install", "Add it to the Plugins menu");
                    });
                    if install {
                        ed.install_reviewed(path, &info.name);
                    }
                }
                Review::Refused { file, why } => {
                    if !file.is_empty() {
                        ui.label(RichText::new(file).strong());
                    }
                    ui.label(why);
                    note(ui, "A plugin is one .oxyaddon file. Nothing was installed.");
                    cells(ui, 2, |c| {
                        close = c.button(true, "Close", "");
                        if c.button(true, "Pick another…", INSTALL_TIP) {
                            ed.request_install_addon = true;
                            close = true;
                        }
                    });
                }
                Review::Done { name, slot } => {
                    ui.label(format!("{name} is in the Plugins menu now."));
                    cells(ui, 2, |c| {
                        close = c.button(true, "Close", "");
                        if c.button(slot.is_some(), "Open it", "Open the plugin's panel") {
                            if let Some(p) = slot.and_then(|i| ed.wasm_plugins.get_mut(i)) {
                                p.show_panel = true;
                            }
                            ed.show_settings = false;
                            close = true;
                        }
                    });
                }
            }
        });
    if close {
        ed.addon_review = None;
    }
}

fn ask(ui: &mut Ui, info: &AddonInfo) {
    ui.label(RichText::new(format!("{} {}", info.name, info.version).trim().to_owned()).heading());
    if !info.description.is_empty() {
        ui.label(&info.description);
    }
    match info.kind {
        AddonKind::Wasm => {
            caption(ui, "When you run it, it can");
            let can = capability_list(info.capabilities);
            if can.is_empty() {
                ui.label("• Show its own panel, nothing more");
            }
            for what in can {
                ui.label(format!("• {what}"));
            }
            note(
                ui,
                "It runs shut off from the rest of this device: no files, no internet, no other apps. Every change it makes is an undo step.",
            );
        }
        AddonKind::Python => {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "This is a Python program. When you run it, it can do anything you can on this computer: read and change files, and use the internet.",
            );
            note(
                ui,
                "Install it only if you trust who made it. It needs Python 3, and it doesn't run until you choose it.",
            );
        }
    }
}

/// Settings > Plugins: install, what each one can do, open and remove.
pub(crate) fn settings_tab(ui: &mut Ui, ed: &mut Editor) {
    if !ed.wasm_loaded {
        ed.load_wasm_plugins();
    }
    ui.heading("Plugins");
    note(ui, "Plugins add tools. Install one from a file; it shows what it can do before anything of it runs.");
    let cols = if ui.available_width() > 420.0 { 2 } else { 1 };
    cells(ui, cols, |c| {
        if c.button(true, "Install plugin…", INSTALL_TIP) {
            ed.request_install_addon = true;
        }
        if PYTHON {
            if c.button(true, "Run Python script…", crate::tips::plain::RUN_SCRIPT) {
                ed.request_run_script = true;
            }
            if c.button(true, "Open plugins folder…", crate::tips::plain::OPEN_PLUGINS_DIR) {
                ed.request_open_plugins_dir = true;
            }
            if c.button(true, "Reload plugins", crate::tips::plain::RELOAD_PLUGINS) {
                ed.request_reload_plugins = true;
            }
        }
    });
    caption(ui, "In the app");
    note(ui, "These run shut off from the rest of the device: no files, no internet, only what is listed.");
    if ed.wasm_plugins.is_empty() {
        ui.label("None installed.");
    }
    let busy = ed.job.is_some();
    let mut remove = None;
    for i in 0..ed.wasm_plugins.len() {
        let dir = ed.wasm_plugins[i].plugin.as_ref().map(|pl| pl.dir.clone());
        entry(ui, |ui| {
            let p = &mut ed.wasm_plugins[i];
            about(ui, &p.name, &p.description);
            if let Some(pl) = &p.plugin {
                note(ui, format!("Can: {}", capability_list(pl.manifest.capabilities).join(" · ")));
            }
            ui.horizontal_wrapped(|ui| {
                let label = if p.show_panel { "Hide panel" } else { "Open panel" };
                if ui.add_enabled(!busy || p.show_panel, egui::Button::new(label)).clicked() {
                    p.show_panel = !p.show_panel;
                }
                if let Some(dir) = &dir {
                    remove_button(ui, &mut ed.confirm_remove_plugin, &mut remove, dir, busy);
                }
            });
        });
    }
    for e in &ed.wasm_plugin_errors {
        ui.label(RichText::new(format!("Not loaded: {e}")).small().color(Color32::from_rgb(230, 140, 90)));
    }
    if PYTHON {
        caption(ui, "Python");
        note(ui, "These are programs of their own: they can read files and use the internet, like anything you run.");
        if ed.plugins.is_empty() {
            ui.label("None installed.");
        }
        for plugin in &ed.plugins.clone() {
            entry(ui, |ui| {
                about(ui, &plugin.name, &plugin.description);
                ui.add(egui::Label::new(RichText::new(plugin.path.display().to_string()).weak().small()).wrap());
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Run").clicked() {
                        ed.request_run_plugin = Some(plugin.path.clone());
                    }
                    remove_button(ui, &mut ed.confirm_remove_plugin, &mut remove, &plugin.path, false);
                });
            });
        }
        if let Some(dir) = crate::plugins::plugins_dir() {
            note(ui, format!("Plugins folder: {}", dir.display()));
        }
    }
    if let Some(path) = remove {
        ed.remove_plugin(&path);
    }
}

fn entry(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
    ui.add_space(4.0);
}

fn about(ui: &mut Ui, name: &str, description: &str) {
    ui.label(RichText::new(name).strong());
    if !description.is_empty() {
        ui.add(egui::Label::new(RichText::new(description).weak().small()).wrap());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plugin_file_is_checked_and_asked_about_before_anything_is_installed() {
        let root = std::env::temp_dir().join(format!("meadow-review-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        crate::wasm_plugins::install_examples(&root.join("src"));
        let file = root.join("squash.oxyaddon");
        std::fs::write(&file, oxy_plugin::addon::pack(&root.join("src/squash")).unwrap()).unwrap();
        let plugins = root.join("plugins");
        std::fs::create_dir_all(&plugins).unwrap();
        let mut ed = Editor::for_tests();
        ed.review_addon_for(&file, &plugins);
        let Some(Review::Ask { info, update, .. }) = &ed.addon_review else { panic!("{:?}", ed.addon_review) };
        assert_eq!((info.name.as_str(), *update), ("Squash", false));
        assert!(!capability_list(info.capabilities).is_empty(), "it says what the plugin can do");
        assert_eq!(std::fs::read_dir(&plugins).unwrap().count(), 0, "nothing is installed yet");
        ed.install_addon_into(&file, &plugins);
        ed.review_addon_for(&file, &plugins);
        assert!(matches!(ed.addon_review, Some(Review::Ask { update: true, .. })));
        // Something else says why it can't.
        std::fs::write(root.join("photo.oxyaddon"), b"not a plugin").unwrap();
        ed.review_addon_for(&root.join("photo.oxyaddon"), &plugins);
        assert!(matches!(ed.addon_review, Some(Review::Refused { .. })));
        let _ = std::fs::remove_dir_all(&root);
    }
}
