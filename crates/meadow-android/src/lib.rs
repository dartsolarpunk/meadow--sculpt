//! Meadow Sculpt for Android. NativeActivity loads this library and calls `android_main`.
#![cfg(target_os = "android")]

use jni::objects::{JObject, JString, JValue};
use jni::refs::Global;
use jni::{JavaVM, jni_sig, jni_str};
use oxy_app::dialogs::Media;
use oxy_app::soft_keyboard::{Field, Typed};
use std::path::{Path, PathBuf};
use winit::platform::android::activity::AndroidApp;

#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    android_logger::init_once(
        android_logger::Config::default().with_max_level(log::LevelFilter::Info).with_tag("MeadowSculpt"),
    );
    // Settings, autosaves and caches go to the app's private storage (read through HOME / XDG by `dirs`).
    if let Some(home) = app.internal_data_path() {
        // SAFETY: runs first thing on the app's main thread, before any other thread exists.
        unsafe {
            std::env::set_var("HOME", &home);
            std::env::set_var("XDG_CONFIG_HOME", home.join("config"));
            std::env::set_var("XDG_DATA_HOME", home.join("data"));
            std::env::set_var("XDG_CACHE_HOME", home.join("cache"));
            std::env::set_var("XDG_STATE_HOME", home.join("state"));
        }
    }
    match Java::new(&app) {
        Ok(java) => oxy_app::dialogs::set_system(java),
        Err(e) => log::error!("the system file picker and clipboard are out of reach: {e}"),
    }
    oxy_app::android_run(app);
}

/// What only Java can ask Android for, through `MeadowActivity`.
struct Java {
    activity: Global<JObject<'static>>,
}

impl Java {
    fn new(app: &AndroidApp) -> jni::errors::Result<Self> {
        // SAFETY: the pointer is this process's Java VM, for as long as the process runs.
        let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) };
        let raw = app.activity_as_ptr().cast();
        vm.attach_current_thread(|env| {
            // SAFETY: `app` keeps the activity's global reference alive here, and it is only borrowed: the
            // cast doesn't own it, and what is kept is a reference of our own.
            let activity = unsafe { env.as_cast_raw::<Global<JObject>>(&raw)? };
            let activity: &JObject = &activity;
            Ok(Self { activity: env.new_global_ref(activity)? })
        })
    }

    /// Calls a method that takes `args` and answers with text.
    fn text(
        &self,
        name: &'static jni::strings::JNIStr,
        sig: jni::signature::MethodSignature<'static, 'static>,
        args: &[JValue],
    ) -> Result<String, String> {
        let vm = JavaVM::singleton().map_err(|e| e.to_string())?;
        vm.attach_current_thread(|env| {
            let text = env.call_method(&self.activity, name, sig, args)?.l()?;
            let text = env.cast_local::<JString>(text)?;
            text.try_to_string(env)
        })
        .map_err(|e: jni::errors::Error| e.to_string())
    }
}

impl Java {
    /// Calls that answer nothing.
    fn tell(&self, call: impl FnOnce(&mut jni::Env) -> jni::errors::Result<()>) -> Result<(), String> {
        let vm = JavaVM::singleton().map_err(|e| e.to_string())?;
        vm.attach_current_thread(call).map_err(|e| e.to_string())
    }
}

/// `pickMedia`'s answer (described there).
fn media(answer: &str) -> Vec<Media> {
    let mut out: Vec<Media> = Vec::new();
    for line in answer.lines() {
        let mut parts = line.split('\t');
        match (parts.next(), parts.next(), parts.next()) {
            (Some("item"), Some(name), Some(length)) => {
                let length = length.parse::<i64>().ok().filter(|ms| *ms >= 0);
                out.push(Media {
                    name: name.to_owned(),
                    clip_seconds: length.map(|ms| ms as f32 / 1000.0),
                    temporary: true,
                    source: parts.next().map(str::to_owned),
                    problem: parts.next().filter(|p| !p.is_empty()).map(str::to_owned),
                    ..Media::default()
                });
            }
            (Some("still"), Some(at), Some(path)) => {
                if let Some(item) = out.last_mut() {
                    item.pictures.push((path.into(), at.parse::<f32>().unwrap_or(0.0) / 1000.0));
                }
            }
            _ => {}
        }
    }
    out
}

/// `nextTyped`'s answer (described at `TypingView.typed`).
fn typed(answer: &str) -> Option<Typed> {
    let mut parts = answer.splitn(5, '\n');
    let (kind, version) = (parts.next()?, parts.next()?.parse().ok()?);
    Some(match kind {
        "T" => {
            let (start, end) = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
            Typed::Text { version, start, end, text: parts.next()?.to_owned() }
        }
        "E" => Typed::Enter { version },
        "C" => Typed::Covers(version.max(0) as u32),
        _ => return None,
    })
}

/// `MeadowActivity`'s answer: paths one per line, nothing, or "!" and what went wrong.
fn files(answer: Result<String, String>) -> Result<Vec<PathBuf>, String> {
    let answer = answer?;
    match answer.strip_prefix('!') {
        Some(why) => Err(why.to_owned()),
        None => Ok(answer.lines().map(PathBuf::from).collect()),
    }
}

impl oxy_app::dialogs::System for Java {
    fn pick(&self, many: bool) -> Result<Vec<PathBuf>, String> {
        files(self.text(jni_str!("pickFiles"), jni_sig!((many: jboolean) -> JString), &[JValue::Bool(many)]))
    }

    fn next_opened(&self) -> Result<Vec<PathBuf>, String> {
        files(self.text(jni_str!("nextOpened"), jni_sig!(() -> JString), &[]))
    }

    fn clipboard_text(&self) -> Option<String> {
        self.text(jni_str!("clipboardText"), jni_sig!(() -> JString), &[]).ok().filter(|t| !t.is_empty())
    }

    fn set_clipboard_text(&self, text: &str) {
        let done = self.tell(|env| {
            let text = JString::new(env, text)?;
            let sig = jni_sig!((text: JString) -> void);
            env.call_method(&self.activity, jni_str!("setClipboardText"), sig, &[JValue::Object(&text)])?;
            Ok(())
        });
        if let Err(e) = done {
            log::warn!("could not copy to the clipboard: {e}");
        }
    }

    fn pick_media(&self) -> Result<Vec<Media>, String> {
        let answer = self.text(jni_str!("pickMedia"), jni_sig!(() -> JString), &[])?;
        match answer.strip_prefix('!') {
            Some(why) => Err(why.to_owned()),
            None => Ok(media(&answer)),
        }
    }

    fn keyboard(&self, field: Option<&Field>) {
        let done = self.tell(|env| {
            let Some(f) = field else {
                env.call_method(&self.activity, jni_str!("endText"), jni_sig!(() -> void), &[])?;
                return Ok(());
            };
            let text = JString::new(env, &f.text)?;
            let sig =
                jni_sig!((version: jint, text: JString, start: jint, end: jint, kind: jint, show: jboolean) -> void);
            let int = |n: usize| JValue::Int(i32::try_from(n).unwrap_or(i32::MAX));
            let args = [
                JValue::Int(f.version),
                JValue::Object(&text),
                int(f.start),
                int(f.end),
                JValue::Int(f.kind as i32),
                JValue::Bool(f.show),
            ];
            env.call_method(&self.activity, jni_str!("editText"), sig, &args)?;
            Ok(())
        });
        if let Err(e) = done {
            log::warn!("the keyboard could not be told: {e}");
        }
    }

    fn next_typed(&self) -> Result<Typed, String> {
        let answer = self.text(jni_str!("nextTyped"), jni_sig!(() -> JString), &[])?;
        typed(&answer).ok_or_else(|| "an answer of an unknown kind".into())
    }

    fn save_copy(&self, file: &Path) -> Result<bool, String> {
        let vm = JavaVM::singleton().map_err(|e| e.to_string())?;
        let answer = vm
            .attach_current_thread(|env| {
                let path = JString::new(env, file.to_string_lossy())?;
                let sig = jni_sig!((path: JString) -> JString);
                let args = [JValue::Object(&path)];
                let text = env.call_method(&self.activity, jni_str!("saveCopy"), sig, &args)?.l()?;
                let text = env.cast_local::<JString>(text)?;
                text.try_to_string(env)
            })
            .map_err(|e: jni::errors::Error| e.to_string())?;
        match answer.strip_prefix('!') {
            Some(why) => Err(why.to_owned()),
            None => Ok(answer == "saved"),
        }
    }

    fn send_to_claude_app(&self, source: &str) -> Result<(), String> {
        self.tell(|env| {
            let source = JString::new(env, source)?;
            let sig = jni_sig!((address: JString) -> void);
            env.call_method(&self.activity, jni_str!("sendToClaudeApp"), sig, &[JValue::Object(&source)])?;
            Ok(())
        })
    }
}
