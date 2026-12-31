//! File > Export's menu rows and the window that says what came of an export (`export_all`).

use crate::editor::{Editor, ExportFormat};
use crate::export_all::{Report, grouped};
use crate::panel_kit::{FitScreen as _, caption, cells, note};
use crate::ui::UiAction;
use egui::RichText;
use std::path::Path;
use std::sync::mpsc;

/// "Export as": a tap on a type opens the save window for it.
pub(crate) fn types_menu(ui: &mut egui::Ui, ed: &Editor, action: &mut Option<UiAction>) {
    for f in ExportFormat::ALL {
        if ui.button(f.label()).clicked() {
            *action = Some(UiAction::ExportAs(f));
            ui.close();
        }
    }
    note(ui, format!("3MF uses {} mm per unit (Preferences > Units / 3D print).", ed.print_scale_mm_per_unit));
}

fn size(bytes: u64) -> String {
    match bytes {
        0..1_000 => format!("{bytes} bytes"),
        1_000..1_000_000 => format!("{} KB", bytes / 1_000),
        1_000_000..100_000_000 => format!("{:.1} MB", bytes as f64 / 1e6),
        _ => format!("{} MB", grouped((bytes / 1_000_000) as usize)),
    }
}

/// Where the file is, in the words a file manager uses.
fn place(path: &Path) -> String {
    let folder = path.parent().unwrap_or(Path::new(""));
    match folder.strip_prefix("/storage/emulated/0") {
        Ok(inside) if inside.starts_with("Android") => {
            "The app's own folder, which other apps can't open. Save a copy to use it elsewhere.".into()
        }
        Ok(inside) => {
            let parts: Vec<String> = inside.iter().map(|p| p.to_string_lossy().into_owned()).collect();
            format!("In {}", parts.join(" > "))
        }
        Err(_) if cfg!(target_os = "android") => {
            "The app's own folder, which other apps can't open. Save a copy to use it elsewhere.".into()
        }
        Err(_) => format!("In {}", folder.display()),
    }
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Shown while a file is being written, and after it until it is closed.
pub(crate) fn window(ctx: &egui::Context, ed: &mut Editor) {
    ed.poll_export();
    if let Some(answer) = ed.export_copy.as_ref().and_then(|rx| match rx.try_recv() {
        Ok(answer) => Some(answer),
        Err(mpsc::TryRecvError::Disconnected) => Some(Err("Android stopped the copy".into())),
        Err(mpsc::TryRecvError::Empty) => None,
    }) {
        ed.export_copy = None;
        ed.export_copied = match answer {
            Ok(true) => Some(Ok(())),
            Ok(false) => None,
            Err(why) => Some(Err(why)),
        };
    }
    if ed.export_run.is_none() && ed.export_report.is_none() {
        return;
    }
    let title = match (&ed.export_run, &ed.export_report) {
        (Some(_), _) => "Exporting…",
        (None, Some(r)) if r.failed.is_some() => "The export didn't work",
        _ => "Exported",
    };
    let mut close = false;
    egui::Window::new(title)
        .id(egui::Id::unique("export_result"))
        .collapsible(false)
        .resizable(false)
        .default_width(380.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .fit_screen(ctx)
        .show(ctx, |ui| {
            ui.set_width(ui.available_width().min(380.0));
            if let Some(run) = &ed.export_run {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(format!("Saving {}", file_name(&run.path)));
                });
                note(ui, "A detailed scene can take a minute. You can go on sculpting.");
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            } else if let Some(report) = ed.export_report.clone() {
                close = result(ui, ed, &report);
            }
        });
    if close {
        ed.export_report = None;
        ed.export_copied = None;
    }
}

/// RETURNS: whether to close the window.
fn result(ui: &mut egui::Ui, ed: &mut Editor, report: &Report) -> bool {
    if let Some(why) = &report.failed {
        ui.label(why.strip_prefix("Export failed: ").unwrap_or(why));
        note(ui, "No file was saved.");
        ui.add_space(6.0);
        return cells(ui, 1, |c| c.button(true, "OK", ""));
    }
    ui.label(RichText::new(file_name(&report.path)).strong());
    ui.label(format!("{}, {}", place(&report.path), size(report.bytes)));
    caption(ui, "In the file");
    for line in &report.contents {
        ui.label(line);
    }
    if !report.notes.is_empty() {
        caption(ui, "Good to know");
        for line in &report.notes {
            ui.add(egui::Label::new(line).wrap());
        }
    }
    match &ed.export_copied {
        Some(Ok(())) => {
            ui.label(RichText::new("The copy is saved.").strong());
        }
        Some(Err(why)) => {
            ui.colored_label(ui.visuals().warn_fg_color, format!("The copy wasn't saved: {why}"));
        }
        None => {}
    }
    ui.add_space(6.0);
    let copying = ed.export_copy.is_some();
    if copying {
        note(ui, "Waiting for the place you pick…");
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
    }
    let mut copy = false;
    let close = cells(ui, if crate::dialogs::SAVE_COPY { 2 } else { 1 }, |c| {
        if crate::dialogs::SAVE_COPY {
            copy = c.button(!copying, "Save a copy…", "Put a copy in Downloads, Drive or another app.");
        }
        c.button(true, "Done", "")
    });
    if copy {
        let (tx, rx) = mpsc::channel();
        let (path, ctx) = (report.path.clone(), ui.ctx().clone());
        std::thread::spawn(move || {
            let _ = tx.send(crate::dialogs::save_copy(&path));
            ctx.request_repaint();
        });
        ed.export_copied = None;
        ed.export_copy = Some(rx);
    }
    close
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_and_sizes_read_like_a_file_manager() {
        assert_eq!(
            place(Path::new("/storage/emulated/0/Documents/Meadow Sculpt/Bust.glb")),
            "In Documents > Meadow Sculpt"
        );
        assert!(place(Path::new("/storage/emulated/0/Android/data/x/files/Bust.glb")).contains("Save a copy"));
        assert_eq!((size(12), size(2_400), size(38_400_000)), ("12 bytes".into(), "2 KB".into(), "38.4 MB".into()));
        assert_eq!(size(213_000_000), "213 MB");
    }

    #[test]
    fn the_window_stays_until_it_is_closed() {
        let ctx = egui::Context::default();
        let mut ed = Editor::for_tests();
        let words = |ed: &mut Editor| {
            let mut text = String::new();
            for _ in 0..2 {
                let out = ctx.run_ui(egui::RawInput::default(), |ui| window(ui.ctx(), ed));
                text = format!("{:?}", out.shapes);
            }
            text
        };
        assert!(!words(&mut ed).contains("Exported"));
        ed.export_report = Some(Report {
            path: "/tmp/Bust.glb".into(),
            status: "Exported".into(),
            bytes: 5_000,
            contents: vec!["3 pieces".into()],
            ..Report::default()
        });
        let shown = words(&mut ed);
        assert!(shown.contains("Bust.glb") && shown.contains("3 pieces"), "{shown}");
        ed.export_report = Some(Report { failed: Some("Export failed: no room".into()), ..Report::default() });
        assert!(words(&mut ed).contains("no room"));
    }
}
