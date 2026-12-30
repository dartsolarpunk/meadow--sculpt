//! Meadow Sculpt for Android. NativeActivity loads this library and calls `android_main`.
#![cfg(target_os = "android")]

use jni::objects::{JObject, JString, JValue};
use jni::refs::Global;
use jni::{JavaVM, jni_sig, jni_str};
use std::path::PathBuf;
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
        let Ok(vm) = JavaVM::singleton() else { return };
        let done = vm.attach_current_thread(|env| -> jni::errors::Result<()> {
            let text = JString::new(env, text)?;
            let sig = jni_sig!((text: JString) -> void);
            env.call_method(&self.activity, jni_str!("setClipboardText"), sig, &[JValue::Object(&text)])?;
            Ok(())
        });
        if let Err(e) = done {
            log::warn!("could not copy to the clipboard: {e}");
        }
    }
}
