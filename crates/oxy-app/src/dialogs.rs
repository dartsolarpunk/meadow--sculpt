//! File and message dialogs.
//! Desktop: the system dialogs (rfd). Android has none, so there an in-app chooser lists the Meadow Sculpt
//! folder (Documents/Meadow Sculpt when the system allows it, otherwise the app's own files folder).

#[cfg(not(target_os = "android"))]
pub use rfd::{AsyncFileDialog, FileHandle, MessageDialog};

/// Draws the Android chooser when one is open. Nothing to draw on desktop.
#[cfg(not(target_os = "android"))]
pub fn ui(_ctx: &egui::Context) {}

/// Whether [`clipboard_text`] can read what was copied in another app. On
/// the desktop the keyboard's own paste does that.
#[cfg(not(target_os = "android"))]
pub const CAN_PASTE: bool = false;

#[cfg(not(target_os = "android"))]
pub fn clipboard_text() -> Option<String> {
    None
}

#[cfg(target_os = "android")]
pub use android::*;

#[cfg(target_os = "android")]
mod android {
    use std::path::{Path, PathBuf};
    use std::sync::{Mutex, OnceLock, mpsc};

    static FOLDER: OnceLock<PathBuf> = OnceLock::new();
    static REQUEST: Mutex<Option<Request>> = Mutex::new(None);

    /// Picks the folder projects and exports go to.
    pub fn set_android_dirs(internal: Option<PathBuf>, external: Option<PathBuf>) {
        let shared = PathBuf::from("/storage/emulated/0/Documents/Meadow Sculpt");
        let candidates =
            [Some(shared), external.map(|p| p.join("Meadow Sculpt")), internal.map(|p| p.join("projects"))];
        for dir in candidates.into_iter().flatten() {
            if std::fs::create_dir_all(&dir).is_ok() && std::fs::write(dir.join(".write-test"), b"").is_ok() {
                let _ = std::fs::remove_file(dir.join(".write-test"));
                let _ = FOLDER.set(dir);
                return;
            }
        }
    }
    pub fn folder() -> PathBuf {
        FOLDER.get().cloned().unwrap_or_else(|| PathBuf::from("."))
    }

    #[derive(Clone, Copy, PartialEq)]
    enum Kind {
        Open,
        OpenMany,
        Save,
    }
    struct Request {
        kind: Kind,
        title: String,
        exts: Vec<String>,
        name: String,
        picked: Vec<PathBuf>,
        files: Option<Vec<(PathBuf, String)>>,
        tx: mpsc::Sender<Option<Vec<PathBuf>>>,
    }

    pub struct FileHandle(PathBuf);
    impl FileHandle {
        pub fn path(&self) -> &Path {
            &self.0
        }
    }

    #[derive(Default)]
    pub struct AsyncFileDialog {
        title: Option<String>,
        exts: Vec<String>,
        name: Option<String>,
    }
    impl AsyncFileDialog {
        pub fn new() -> Self {
            Self::default()
        }
        pub fn add_filter(mut self, _name: impl Into<String>, extensions: &[impl ToString]) -> Self {
            self.exts.extend(extensions.iter().map(|e| e.to_string().to_ascii_lowercase()));
            self
        }
        pub fn set_file_name(mut self, name: impl Into<String>) -> Self {
            self.name = Some(name.into());
            self
        }
        pub fn set_title(mut self, title: impl Into<String>) -> Self {
            self.title = Some(title.into());
            self
        }
        pub fn set_parent<W: ?Sized>(self, _parent: &W) -> Self {
            self
        }
        fn ask(self, kind: Kind) -> mpsc::Receiver<Option<Vec<PathBuf>>> {
            let (tx, rx) = mpsc::channel();
            let title = self.title.unwrap_or_else(|| match kind {
                Kind::Save => "Save".into(),
                _ => "Open".into(),
            });
            let request = Request {
                kind,
                title,
                exts: self.exts,
                name: self.name.unwrap_or_default(),
                picked: Vec::new(),
                files: None,
                tx,
            };
            if let Ok(mut slot) = REQUEST.lock() {
                if let Some(old) = slot.take() {
                    let _ = old.tx.send(None);
                }
                *slot = Some(request);
            }
            rx
        }
        // The app runs these futures on their own thread (pollster), so waiting on the channel is fine.
        pub fn pick_file(self) -> impl std::future::Future<Output = Option<FileHandle>> + Send + 'static {
            let rx = self.ask(Kind::Open);
            async move { rx.recv().ok().flatten().and_then(|v| v.into_iter().next()).map(FileHandle) }
        }
        pub fn pick_files(self) -> impl std::future::Future<Output = Option<Vec<FileHandle>>> + Send + 'static {
            let rx = self.ask(Kind::OpenMany);
            async move { rx.recv().ok().flatten().map(|v| v.into_iter().map(FileHandle).collect()) }
        }
        pub fn save_file(self) -> impl std::future::Future<Output = Option<FileHandle>> + Send + 'static {
            let rx = self.ask(Kind::Save);
            async move { rx.recv().ok().flatten().and_then(|v| v.into_iter().next()).map(FileHandle) }
        }
    }

    /// Android has no message boxes here: messages go to the log.
    #[derive(Default)]
    pub struct MessageDialog {
        title: String,
        text: String,
    }
    impl MessageDialog {
        pub fn new() -> Self {
            Self::default()
        }
        pub fn set_title(mut self, t: impl Into<String>) -> Self {
            self.title = t.into();
            self
        }
        pub fn set_description(mut self, t: impl Into<String>) -> Self {
            self.text = t.into();
            self
        }
        pub fn show(self) {
            log::error!("{}: {}", self.title, self.text);
        }
    }

    fn list(exts: &[String]) -> Vec<(PathBuf, String)> {
        let mut out: Vec<(PathBuf, String, std::time::SystemTime)> = std::fs::read_dir(folder())
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                if !p.is_file() {
                    return None;
                }
                let ext = p.extension().map(|x| x.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
                if !exts.is_empty() && !exts.iter().any(|x| *x == ext) {
                    return None;
                }
                let name = p.file_name()?.to_string_lossy().into_owned();
                let when = e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
                Some((p, name, when))
            })
            .collect();
        out.sort_by(|a, b| b.2.cmp(&a.2));
        out.into_iter().map(|(p, n, _)| (p, n)).collect()
    }

    /// The chooser window. Called once per frame from the app's UI.
    pub fn ui(ctx: &egui::Context) {
        let Ok(mut slot) = REQUEST.lock() else { return };
        let Some(req) = slot.as_mut() else { return };
        if req.files.is_none() {
            req.files = Some(list(&req.exts));
        }
        let mut done: Option<Option<Vec<PathBuf>>> = None;
        let folder = folder();
        egui::Window::new(req.title.clone())
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .default_width(ctx.content_rect().width().min(560.0) - 32.0)
            .show(ctx, |ui| {
                ui.label(egui::RichText::new(folder.display().to_string()).small().weak());
                if !req.exts.is_empty() {
                    ui.label(egui::RichText::new(format!("Files: .{}", req.exts.join(", ."))).small().weak());
                }
                ui.add_space(6.0);
                let files = req.files.clone().unwrap_or_default();
                egui::ScrollArea::vertical().max_height(ctx.content_rect().height() * 0.45).show(ui, |ui| {
                    if files.is_empty() {
                        ui.label("No matching files here yet. Copy files into this folder to open them.");
                    }
                    for (path, name) in &files {
                        let on = req.picked.contains(path);
                        let row =
                            ui.add_sized([ui.available_width(), 40.0], egui::Button::selectable(on, name.as_str()));
                        if row.clicked() {
                            match req.kind {
                                Kind::Save => req.name = name.clone(),
                                Kind::Open => req.picked = vec![path.clone()],
                                Kind::OpenMany => {
                                    if on {
                                        req.picked.retain(|p| p != path);
                                    } else {
                                        req.picked.push(path.clone());
                                    }
                                }
                            }
                        }
                    }
                });
                ui.add_space(8.0);
                if req.kind == Kind::Save {
                    ui.horizontal(|ui| {
                        ui.label("Name");
                        ui.add(egui::TextEdit::singleline(&mut req.name).desired_width(f32::INFINITY));
                    });
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let label = if req.kind == Kind::Save { "Save" } else { "Open" };
                    let ready =
                        if req.kind == Kind::Save { !req.name.trim().is_empty() } else { !req.picked.is_empty() };
                    if ui.add_enabled(ready, egui::Button::new(label).min_size([96.0, 40.0].into())).clicked() {
                        if req.kind == Kind::Save {
                            let mut name = req.name.trim().replace(['/', '\\'], "_");
                            if let Some(ext) = req.exts.first()
                                && !name.to_ascii_lowercase().ends_with(&format!(".{ext}"))
                            {
                                name = format!("{name}.{ext}");
                            }
                            done = Some(Some(vec![folder.join(name)]));
                        } else {
                            done = Some(Some(req.picked.clone()));
                        }
                    }
                    if ui.add(egui::Button::new("Cancel").min_size([96.0, 40.0].into())).clicked() {
                        done = Some(None);
                    }
                });
            });
        if let Some(result) = done
            && let Some(req) = slot.take()
        {
            let _ = req.tx.send(result);
        }
    }
}
