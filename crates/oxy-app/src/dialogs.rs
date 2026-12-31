//! File and message dialogs.
//! Desktop: the system dialogs (rfd). On Android an in-app chooser lists the Meadow Sculpt folder
//! (Documents/Meadow Sculpt when the system allows it, otherwise the app's own files folder) and opens
//! Android's own file picker for everything else. What that picks, and what other apps open with or share
//! to Meadow Sculpt, is copied into the app's storage first, so it can always be read.

#[cfg(not(target_os = "android"))]
pub use rfd::{AsyncFileDialog, FileHandle, MessageDialog};

/// Draws the Android chooser when one is open. Nothing to draw on desktop.
#[cfg(not(target_os = "android"))]
pub fn ui(_ctx: &egui::Context) {}

/// The in-app file chooser's title while it is open. The desktop's is not the app's.
#[cfg(not(target_os = "android"))]
pub(crate) fn chooser_title() -> Option<String> {
    None
}

/// Whether [`clipboard_text`] can read what was copied in another app. On
/// the desktop the keyboard's own paste does that.
#[cfg(not(target_os = "android"))]
pub const CAN_PASTE: bool = false;

#[cfg(not(target_os = "android"))]
pub fn clipboard_text() -> Option<String> {
    None
}

/// Files other apps opened with, or shared to, Meadow Sculpt since the last call.
#[cfg(not(target_os = "android"))]
pub(crate) fn take_opened() -> Opened {
    Opened::default()
}

#[cfg(not(target_os = "android"))]
pub(crate) fn set_clipboard_text(_text: &str) {}

/// One picture or clip the user picked for Claude.
#[derive(Debug, Clone, Default)]
pub struct Media {
    pub name: String,
    /// The clip's length. `None`: a picture.
    pub clip_seconds: Option<f32>,
    /// The picture, or the clip's stills with their times in seconds.
    pub pictures: Vec<(std::path::PathBuf, f32)>,
    /// The files were made for this and can go once they are read.
    pub temporary: bool,
    /// Where Android can find the original again.
    pub source: Option<String>,
    /// Why there is nothing to read.
    pub problem: Option<String>,
}

/// Ask for pictures and clips. Call this on the app's thread; what it
/// returns waits for the answer, so run that on another one.
#[cfg(not(target_os = "android"))]
pub(crate) fn pick_media() -> impl FnOnce() -> Result<Vec<Media>, String> + Send + 'static {
    let picked = AsyncFileDialog::new()
        .set_title("Attach pictures")
        .add_filter("Pictures", crate::claude_attach::EXTENSIONS)
        .pick_files();
    move || {
        let files = pollster::block_on(picked).unwrap_or_default();
        Ok(files
            .iter()
            .map(|f| Media { name: f.file_name(), pictures: vec![(f.path().to_path_buf(), 0.0)], ..Media::default() })
            .collect())
    }
}

/// Clips can be attached: only Android can take pictures out of them.
#[cfg(not(target_os = "android"))]
pub(crate) const CLIPS: bool = false;

#[cfg(not(target_os = "android"))]
pub(crate) fn has_keyboard() -> bool {
    false
}

#[cfg(not(target_os = "android"))]
pub(crate) fn keyboard(_field: Option<&crate::soft_keyboard::Field>) {}

#[cfg(not(target_os = "android"))]
pub(crate) fn send_to_claude_app(_source: &str) -> Result<(), String> {
    Err("Only on Android.".into())
}

/// Android can put a copy of a file wherever the person picks. On the desktop the save window does that.
#[cfg(not(target_os = "android"))]
pub(crate) const SAVE_COPY: bool = false;

#[cfg(not(target_os = "android"))]
pub(crate) fn save_copy(_file: &std::path::Path) -> Result<bool, String> {
    Err("Only on Android.".into())
}

/// See [`take_opened`].
#[derive(Debug, Default)]
pub(crate) struct Opened {
    pub files: Vec<std::path::PathBuf>,
    pub error: Option<String>,
}

#[cfg(target_os = "android")]
pub use android::*;

#[cfg(any(target_os = "android", test))]
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) mod android {
    use super::{Media, Opened};
    use crate::panel_kit::FitScreen;
    use crate::soft_keyboard::{Field, Typed};
    use std::path::{Path, PathBuf};
    use std::sync::{Mutex, OnceLock, mpsc};

    static FOLDER: OnceLock<PathBuf> = OnceLock::new();
    static REQUEST: Mutex<Option<Request>> = Mutex::new(None);

    static SYSTEM: OnceLock<Box<dyn System>> = OnceLock::new();
    static WAKE: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
    static OPENED: Mutex<Vec<Result<Vec<PathBuf>, String>>> = Mutex::new(Vec::new());

    /// How many files from other apps are kept in the app's storage: more than the recent list shows.
    const KEEP_OPENED: usize = 30;

    /// What only Android can do for the app (crates/meadow-android).
    pub trait System: Send + Sync {
        /// Show the system file picker and wait. The files are copies in the app's storage; none means cancelled.
        fn pick(&self, many: bool) -> Result<Vec<PathBuf>, String>;
        /// Wait for the next files another app opens with, or shares to, this one.
        fn next_opened(&self) -> Result<Vec<PathBuf>, String>;
        fn clipboard_text(&self) -> Option<String>;
        fn set_clipboard_text(&self, text: &str);
        /// Show the system picker for pictures and clips and wait. A clip comes as still pictures.
        fn pick_media(&self) -> Result<Vec<Media>, String>;
        /// Tell the on-screen keyboard which text it edits, or put it away.
        fn keyboard(&self, field: Option<&Field>);
        /// Wait for what the on-screen keyboard does next.
        fn next_typed(&self) -> Result<Typed, String>;
        /// Open the Claude app with the picture or clip at `source` attached.
        fn send_to_claude_app(&self, source: &str) -> Result<(), String>;
        /// Ask with the system's save window where to put a copy of `file`, and wait until it is there.
        /// RETURNS: false when the person cancelled.
        fn save_copy(&self, file: &Path) -> Result<bool, String>;
    }

    pub(crate) const SAVE_COPY: bool = true;

    pub(crate) fn save_copy(file: &Path) -> Result<bool, String> {
        SYSTEM.get().ok_or("Android can't be reached")?.save_copy(file)
    }

    pub(crate) const CLIPS: bool = true;

    /// Whether Android has the keyboard's stand-in field (see `soft_keyboard`).
    pub(crate) fn has_keyboard() -> bool {
        SYSTEM.get().is_some()
    }

    pub(crate) fn keyboard(field: Option<&Field>) {
        if let Some(system) = SYSTEM.get() {
            system.keyboard(field);
        }
    }

    pub(crate) fn pick_media() -> impl FnOnce() -> Result<Vec<Media>, String> + Send + 'static {
        || SYSTEM.get().ok_or("Android's file picker can't be reached")?.pick_media()
    }

    pub(crate) fn send_to_claude_app(source: &str) -> Result<(), String> {
        SYSTEM.get().ok_or("Android can't be reached")?.send_to_claude_app(source)
    }

    pub fn set_system(system: impl System + 'static) {
        let _ = SYSTEM.set(Box::new(system));
    }

    pub const CAN_PASTE: bool = true;

    pub fn clipboard_text() -> Option<String> {
        SYSTEM.get()?.clipboard_text()
    }

    pub(crate) fn set_clipboard_text(text: &str) {
        if let Some(system) = SYSTEM.get() {
            system.set_clipboard_text(text);
        }
    }

    /// Start listening for files from other apps; `wake` makes the app look at [`take_opened`].
    pub(crate) fn listen(wake: impl Fn() + Send + Sync + 'static) {
        let Some(system) = SYSTEM.get() else { return };
        if WAKE.set(Box::new(wake)).is_err() {
            return;
        }
        std::thread::spawn(move || {
            loop {
                match system.next_typed() {
                    Ok(typed) => {
                        crate::soft_keyboard::typed(typed);
                        if let Some(wake) = WAKE.get() {
                            wake();
                        }
                    }
                    Err(why) => {
                        log::warn!("the keyboard can't be heard: {why}");
                        std::thread::sleep(std::time::Duration::from_secs(1));
                    }
                }
            }
        });
        std::thread::spawn(move || {
            if let Some(dir) = dirs::home_dir() {
                forget_old(&dir.join("Opened"));
            }
            loop {
                let next = system.next_opened().map(keep);
                match &next {
                    Ok(files) => log::info!("{} file(s) from another app", files.len()),
                    Err(why) => log::warn!("a file from another app could not be read: {why}"),
                }
                let failed = next.is_err();
                if let Ok(mut queue) = OPENED.lock() {
                    queue.push(next);
                }
                if let Some(wake) = WAKE.get() {
                    wake();
                }
                if failed {
                    // Never spin when Java is gone.
                    std::thread::sleep(std::time::Duration::from_secs(1));
                }
            }
        });
    }

    pub(crate) fn take_opened() -> Opened {
        let mut out = Opened::default();
        for next in OPENED.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default() {
            match next {
                Ok(files) => out.files.extend(files),
                Err(why) => out.error = Some(why),
            }
        }
        out
    }

    /// A project from another app goes to the Meadow Sculpt folder, where saving it leaves it in reach.
    /// Other files are only read, so they stay in the app's storage.
    fn keep(files: Vec<PathBuf>) -> Vec<PathBuf> {
        files.into_iter().map(|p| keep_in(&folder(), p)).collect()
    }

    pub(super) fn keep_in(folder: &Path, path: PathBuf) -> PathBuf {
        let project = path.extension().is_some_and(|e| e.eq_ignore_ascii_case(oxy_doc::format::EXTENSION));
        let (true, Some(stem)) = (project, path.file_stem().map(|s| s.to_string_lossy().into_owned())) else {
            return path;
        };
        let free = (1..1000)
            .map(|n| if n == 1 { stem.clone() } else { format!("{stem} {n}") })
            .map(|name| folder.join(format!("{name}.{}", oxy_doc::format::EXTENSION)))
            .find(|p| !p.exists());
        match free {
            Some(to) if std::fs::copy(&path, &to).is_ok() => {
                let _ = std::fs::remove_file(&path);
                to
            }
            _ => path,
        }
    }

    /// Drop the oldest copies of other apps' files.
    pub(super) fn forget_old(dir: &Path) {
        let mut copies: Vec<PathBuf> =
            std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
        copies.sort();
        for old in copies.iter().rev().skip(KEEP_OPENED) {
            let _ = std::fs::remove_dir_all(old);
        }
    }

    /// The picked files this dialog can use. The system picker offers every file, so say so when none is.
    /// The rest stay beside them, for a model that names its material file.
    pub(super) fn usable(files: Vec<PathBuf>, exts: &[String]) -> Result<Vec<PathBuf>, String> {
        let name = files.first().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
        let fits = |p: &PathBuf| {
            exts.is_empty() || p.extension().is_some_and(|x| exts.iter().any(|e| x.eq_ignore_ascii_case(e)))
        };
        let good: Vec<PathBuf> = files.into_iter().filter(fits).collect();
        match name {
            Some(name) if good.is_empty() => {
                Err(format!("{name} can't be opened here. This takes {}.", ext_list(exts)))
            }
            _ => Ok(good),
        }
    }

    fn ext_list(exts: &[String]) -> String {
        let mut seen: Vec<String> = Vec::new();
        for e in exts {
            let e = format!(".{}", e.to_ascii_lowercase());
            if !seen.contains(&e) {
                seen.push(e);
            }
        }
        seen.join(", ")
    }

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
    #[derive(Clone)]
    struct Entry {
        path: PathBuf,
        name: String,
        /// Android lets the app read its own files here. Another app's go through the system picker.
        readable: bool,
    }
    struct Request {
        kind: Kind,
        title: String,
        exts: Vec<String>,
        name: String,
        picked: Vec<PathBuf>,
        files: Option<Vec<Entry>>,
        /// The system picker is in front, or its files are being copied in.
        browsing: Option<mpsc::Receiver<Result<Vec<PathBuf>, String>>>,
        problem: Option<String>,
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
                browsing: None,
                problem: None,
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

    fn list(exts: &[String]) -> Vec<Entry> {
        let mut out: Vec<(Entry, std::time::SystemTime)> = std::fs::read_dir(folder())
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let path = e.path();
                if !path.is_file() {
                    return None;
                }
                let ext = path.extension().map(|x| x.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
                if !exts.is_empty() && !exts.contains(&ext) {
                    return None;
                }
                let name = path.file_name()?.to_string_lossy().into_owned();
                let when = e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
                let readable = std::fs::File::open(&path).is_ok();
                Some((Entry { path, name, readable }, when))
            })
            .collect();
        out.sort_by_key(|(_, when)| std::cmp::Reverse(*when));
        out.into_iter().map(|(e, _)| e).collect()
    }

    /// Put Android's file picker in front of this request.
    fn browse(ctx: &egui::Context, req: &mut Request) {
        let (tx, rx) = mpsc::channel();
        let (many, exts, ctx) = (req.kind == Kind::OpenMany, req.exts.clone(), ctx.clone());
        std::thread::spawn(move || {
            let picked = match SYSTEM.get() {
                Some(system) => system.pick(many).and_then(|files| usable(files, &exts)).map(keep),
                None => Err("Android's file picker can't be reached".into()),
            };
            let _ = tx.send(picked);
            ctx.request_repaint();
        });
        req.problem = None;
        req.browsing = Some(rx);
    }

    pub(crate) fn chooser_title() -> Option<String> {
        REQUEST.lock().ok()?.as_ref().map(|r| r.title.clone())
    }

    /// The chooser window. Called once per frame from the app's UI.
    pub fn ui(ctx: &egui::Context) {
        let Ok(mut slot) = REQUEST.lock() else { return };
        let Some(req) = slot.as_mut() else { return };
        if req.files.is_none() {
            req.files = Some(list(&req.exts));
        }
        let mut done: Option<Option<Vec<PathBuf>>> = None;
        match req.browsing.as_ref().map(|rx| rx.try_recv()) {
            Some(Ok(Ok(files))) if files.is_empty() => req.browsing = None,
            Some(Ok(Ok(files))) => done = Some(Some(files)),
            Some(Ok(Err(why))) => {
                req.browsing = None;
                req.problem = Some(why);
            }
            Some(Err(mpsc::TryRecvError::Disconnected)) => req.browsing = None,
            Some(Err(mpsc::TryRecvError::Empty)) | None => {}
        }
        if done.is_none() {
            egui::Window::new(req.title.clone())
                .id(egui::Id::unique("android_file_chooser"))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .default_width(480.0)
                .fit_screen(ctx)
                // The list scrolls by itself; the whole window only where a screen is too short for the rest.
                .vscroll(ctx.content_rect().height() < 560.0)
                .show(ctx, |ui| {
                    ui.set_width(ui.available_width().min(480.0));
                    chooser(ui, req, &mut done);
                });
        }
        if let Some(result) = done
            && let Some(req) = slot.take()
        {
            let _ = req.tx.send(result);
        }
    }

    fn chooser(ui: &mut egui::Ui, req: &mut Request, done: &mut Option<Option<Vec<PathBuf>>>) {
        use crate::panel_kit::{caption, cells, note};
        let save = req.kind == Kind::Save;
        if req.browsing.is_some() {
            ui.label("Waiting for the file you pick…");
            ui.add_space(6.0);
            if ui.button("Cancel").clicked() {
                *done = Some(None);
            }
            return;
        }
        if !save {
            let button = egui::Button::new(egui::RichText::new("Browse this device…").strong());
            if ui.add_sized([ui.available_width(), 44.0], button).clicked() {
                browse(ui.ctx(), req);
            }
            note(ui, "Downloads, Drive and other apps' files.");
        }
        if let Some(why) = &req.problem {
            ui.colored_label(ui.visuals().warn_fg_color, why);
        }
        caption(ui, if save { "Meadow Sculpt folder" } else { "Or from the Meadow Sculpt folder" });
        let files = req.files.clone().unwrap_or_default();
        let mut elsewhere = false;
        let height = (ui.ctx().content_rect().height() * 0.4).max(80.0);
        egui::ScrollArea::vertical().max_height(height).auto_shrink([false, true]).show(ui, |ui| {
            if files.is_empty() {
                ui.label(if save { "Nothing saved here yet." } else { "No matching files here." });
            }
            for file in &files {
                let on = req.picked.contains(&file.path);
                let button = egui::Button::selectable(on, file.name.as_str()).truncate();
                let row = ui.add_sized([ui.available_width(), 40.0], button);
                if !row.clicked() {
                    continue;
                }
                req.problem = None;
                match req.kind {
                    Kind::Save => req.name = file.name.clone(),
                    _ if !file.readable => elsewhere = true,
                    Kind::Open => req.picked = vec![file.path.clone()],
                    Kind::OpenMany if on => req.picked.retain(|p| *p != file.path),
                    Kind::OpenMany => req.picked.push(file.path.clone()),
                }
            }
        });
        if elsewhere {
            req.problem = Some("Another app put that file here, so Android asks you to pick it: tap Browse this device, then Documents, then Meadow Sculpt.".into());
        }
        if save {
            crate::panel_kit::row(ui, "Name", |ui| {
                ui.add(egui::TextEdit::singleline(&mut req.name).desired_width(ui.available_width()));
            });
        }
        ui.add_space(6.0);
        cells(ui, 2, |c| {
            if c.button(true, "Cancel", "") {
                *done = Some(None);
            }
            let ready = if save { !req.name.trim().is_empty() } else { !req.picked.is_empty() };
            if c.button(ready, if save { "Save" } else { "Open" }, "") {
                *done = Some(Some(if save {
                    let mut name = req.name.trim().replace(['/', '\\'], "_");
                    if let Some(ext) = req.exts.first()
                        && !name.to_ascii_lowercase().ends_with(&format!(".{ext}"))
                    {
                        name = format!("{name}.{ext}");
                    }
                    vec![folder().join(name)]
                } else {
                    req.picked.clone()
                }));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::android::{forget_old, keep_in, usable};
    use std::path::PathBuf;

    #[test]
    fn files_from_other_apps_are_checked_and_kept_where_they_can_be_saved() {
        let root = std::env::temp_dir().join(format!("meadow-opened-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (copies, folder) = (root.join("Opened"), root.join("Meadow Sculpt"));
        std::fs::create_dir_all(&folder).unwrap();
        for n in 0..40 {
            std::fs::create_dir_all(copies.join(format!("{}", 1000 + n))).unwrap();
        }
        // A project moves to the shared folder and never replaces one with its name.
        let incoming = copies.join("1039/Bust.oxb");
        std::fs::write(folder.join("Bust.oxb"), b"mine").unwrap();
        std::fs::write(&incoming, b"theirs").unwrap();
        let kept = keep_in(&folder, incoming.clone());
        assert_eq!(kept, folder.join("Bust 2.oxb"));
        assert_eq!(std::fs::read(folder.join("Bust.oxb")).unwrap(), b"mine");
        assert_eq!(std::fs::read(&kept).unwrap(), b"theirs");
        assert!(!incoming.exists());
        // A mesh stays where it was copied.
        let mesh = copies.join("1039/head.obj");
        std::fs::write(&mesh, b"v 0 0 0").unwrap();
        assert_eq!(keep_in(&folder, mesh.clone()), mesh);
        // Only the newest copies stay.
        forget_old(&copies);
        assert_eq!(std::fs::read_dir(&copies).unwrap().count(), 30);
        assert!(mesh.exists() && !copies.join("1000").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_pick_the_dialog_cannot_use_says_what_it_takes() {
        let exts = ["obj", "OBJ", "stl"].map(String::from);
        let pick = |names: &[&str]| usable(names.iter().map(PathBuf::from).collect(), &exts);
        assert_eq!(pick(&["a/head.OBJ", "a/head.mtl"]).unwrap(), [PathBuf::from("a/head.OBJ")]);
        assert_eq!(pick(&[]).unwrap(), Vec::<PathBuf>::new(), "cancelled");
        let why = pick(&["a/photo.jpg"]).unwrap_err();
        assert!(why.contains("photo.jpg") && why.contains(".obj, .stl"), "{why}");
    }
}
