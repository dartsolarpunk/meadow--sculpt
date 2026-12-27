//! Meadow Sculpt for Android. NativeActivity loads this library and calls `android_main`.
#![cfg(target_os = "android")]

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
    oxy_app::android_run(app);
}
