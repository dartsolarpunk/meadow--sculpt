//! OxyBrush: an open-source digital sculpting application.

// Release builds on Windows are GUI apps: no console window.

mod activity;
mod agent;
mod agent_control;
mod agent_screen;
mod alpha_library;
mod app;
mod blend_export;
mod bridge;
mod brush_looks;
mod brush_shelves;
mod claude_attach;
mod claude_host;
mod claude_panel;
mod claude_remote;
mod cloth_ui;
mod color_filter_ui;
mod custom_layout;
mod custom_menus;
mod decimate_ui;
mod deform_ui;
pub mod dialogs;
mod document;
mod drape_ui;
mod editor;
mod export_all;
mod export_ui;
mod fur;
mod gizmo_ops;
mod group_paint;
mod guide;
mod instances;
mod instances_ui;
mod keymap;
mod licenses;
mod lighter;
mod lights_ui;
mod links;
mod live_boolean_ui;
mod living;
mod living_ui;
mod matcap_color_ui;
mod matcaps;
mod measure_ui;
mod menu_dock;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod menu_model;
#[cfg(target_os = "macos")]
mod native_menu;
mod navigation_preview;
mod navigation_timing;
mod oxymorph;
mod oxyspheres;
mod oxyspheres_ui;
mod palette;
mod panel_kit;
mod parts;
mod parts_ui;
mod performance_report;
mod physics_anim;
mod physics_interop;
mod physics_ui;
mod pieces_ops;
mod pin_paint;
mod plugins;
mod plugins_ui;
mod polyedit;
mod polyedit_ui;
mod polyknife;
mod pose;
mod presets;
mod primitive_ui;
mod references;
mod retopo;
mod retopo_ui;
mod scale_cover_ui;
mod select_shapes;
mod select_tool;
mod select_ui;
mod settings;
mod shot_camera;
mod shot_preview;
mod snapshot;
pub mod soft_keyboard;
mod splash;
mod split_view;
mod subdivide_project_ui;
mod support;
mod surface_noise_ui;
mod svg_ui;
mod tessera_ui;
mod text_geometry_ui;
mod tips;
mod title_bar;
mod touch_input;
mod transform_ui;
mod tube;
mod tube_ui;
mod ui;
mod updates;
mod vdm_bake;
mod vdm_import;
mod viewport_image;
mod wasm_plugins;
mod widgets;
mod workspace_profiles;
// Transform gimbal, snapping, groups and Boolean tools (job gimbal).
mod boolean_ops;
mod gimbal_ui;
mod groups_ops;
mod groups_ui;

use std::path::PathBuf;

#[cfg(target_os = "linux")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BackendChoice {
    Auto,
    X11,
    Wayland,
}

#[cfg(target_os = "linux")]
fn detect_linux_tablet() -> Option<String> {
    if let Ok(content) = std::fs::read_to_string("/proc/bus/input/devices") {
        for line in content.lines() {
            if line.starts_with("N: Name=") {
                let lower = line.to_ascii_lowercase();
                if lower.contains("wacom")
                    || lower.contains("huion")
                    || lower.contains("kamvas")
                    || lower.contains("xp-pen")
                    || lower.contains("xppen")
                    || lower.contains("gaomon")
                    || lower.contains("ugee")
                    || lower.contains("pen tablet")
                    || lower.contains("tablet monitor")
                    || lower.contains("stylus")
                    || (lower.contains("pen") && lower.contains("tablet"))
                {
                    let name = line.strip_prefix("N: Name=").unwrap_or(line).trim_matches('"');
                    return Some(name.to_string());
                }
            }
        }
    }
    if let Ok(entries) = std::fs::read_dir("/sys/class/input") {
        for entry in entries.flatten() {
            let name_path = entry.path().join("device/name");
            if let Ok(name) = std::fs::read_to_string(name_path) {
                let lower = name.to_ascii_lowercase();
                if lower.contains("wacom")
                    || lower.contains("huion")
                    || lower.contains("kamvas")
                    || lower.contains("xp-pen")
                    || lower.contains("xppen")
                    || lower.contains("gaomon")
                    || lower.contains("ugee")
                    || lower.contains("pen tablet")
                    || lower.contains("tablet monitor")
                    || lower.contains("stylus")
                {
                    return Some(name.trim().to_string());
                }
            }
        }
    }
    None
}

/// Desktop start: reads the command line, then runs the app.
pub fn desktop_main() {
    let mut files: Vec<PathBuf> = Vec::new();
    let mut link_launch = false;
    let mut auto = app::AutoRun::default();
    #[cfg(target_os = "linux")]
    let mut backend_choice = BackendChoice::Auto;
    let mut args = std::env::args().skip(1).peekable();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--version" | "-V" => {
                println!("oxybrush {}", env!("CARGO_PKG_VERSION"));
                return;
            }
            "--help" | "-h" => {
                println!(
                    "Usage: oxybrush [PROJECT.oxb|MESH.obj|MESH.stl]... [--layout standard|compact|touch] [--backend x11|wayland] [--x11] [--set KEY=VALUE]... [--screenshot OUT.png] [--splash-at SECONDS] [--gizmo piece|group] [--demo] [--profile-navigation] [--open-keymap [mmb|right-drag|pen]] [--open-licenses] [--link MANIFEST]\n\nPROJECT.oxb opens the project (a .oxylink.json next to it marks a document from OxyCharacter, which File > Send back to OxyCharacter returns to); a mesh file is imported\n--backend selects windowing backend on Linux (x11 or wayland)\n--x11 shortcut for --backend x11 (recommended for drawing tablets / pens under Wayland)\n--splash-at shows the start splash with its scene held at that moment (for screenshots)\n--gizmo opens the transform gizmo once the files are open (group: on the first group in the Pieces list), for screenshots\n--set changes a setting for this start, e.g. --set shelf=bottom (keys as in settings.txt)\n--profile-navigation includes CPU frame times in Help > Copy performance report\n--open-keymap opens Settings > Keymap (add mmb for the middle-mouse preset)\n--open-licenses opens Help > Licenses & credits\n--link opens an *.oxylink.json link manifest in the running OxyBrush window, or starts one"
                );
                return;
            }
            "--backend" => {
                #[allow(unused_variables)]
                let v = args.next().unwrap_or_default();
                #[cfg(target_os = "linux")]
                {
                    match v.to_ascii_lowercase().as_str() {
                        "x11" => backend_choice = BackendChoice::X11,
                        "wayland" => backend_choice = BackendChoice::Wayland,
                        _ => {
                            eprintln!("unknown backend {v:?}: use x11 or wayland");
                            return;
                        }
                    }
                }
            }
            "--x11" => {
                #[cfg(target_os = "linux")]
                {
                    backend_choice = BackendChoice::X11;
                }
            }
            "--screenshot" => auto.screenshot = args.next().map(PathBuf::from),
            "--demo" => auto.demo = true,
            "--gizmo" => auto.open_gizmo = Some(args.next().is_some_and(|v| v == "group")),
            "--splash-at" | "--intro-at" => auto.splash_at = args.next().and_then(|v| v.parse().ok()),
            "--profile-navigation" => auto.profile_navigation = true,
            "--link" => {
                if let Some(p) = args.next().map(PathBuf::from) {
                    link_launch = true;
                    files.push(p);
                }
            }
            "--set" => auto.overrides.extend(args.next()),
            "--open-theme" => auto.open_theme = true,
            "--open-licenses" => auto.open_licenses = true,
            "--open-keymap" => {
                auto.open_keymap = Some(match args.peek().map(String::as_str) {
                    Some("mmb") => {
                        args.next();
                        keymap::Preset::MmbOrbit
                    }
                    Some("right-drag" | "zbrush") => {
                        args.next();
                        keymap::Preset::RightDrag
                    }
                    Some("oxybrush") => {
                        args.next();
                        keymap::Preset::OxyBrush
                    }
                    Some("pen") => {
                        args.next();
                        keymap::Preset::Pen
                    }
                    _ => keymap::Preset::OxyBrush,
                });
            }
            "--layout" => {
                let v = args.next().unwrap_or_default();
                match settings::UiLayout::ALL.into_iter().find(|l| format!("{l:?}").eq_ignore_ascii_case(&v)) {
                    Some(l) => auto.layout = Some(l),
                    None => {
                        eprintln!("unknown layout {v:?}: use standard, compact or touch");
                        return;
                    }
                }
            }
            _ => files.push(PathBuf::from(a)),
        }
    }

    #[cfg(target_os = "linux")]
    if backend_choice == BackendChoice::Auto
        && let Ok(env_b) = std::env::var("OXY_BACKEND")
    {
        match env_b.to_ascii_lowercase().as_str() {
            "x11" => backend_choice = BackendChoice::X11,
            "wayland" => backend_choice = BackendChoice::Wayland,
            _ => {}
        }
    }

    // Finder shows `.oxb` projects with OxyBrush's icon only once macOS has
    // registered the app; not in automated runs.
    #[cfg(target_os = "macos")]
    if auto.screenshot.is_none() {
        support::register_document_types();
    }

    #[cfg_attr(not(any(target_os = "macos", target_os = "linux")), allow(unused_mut))]
    let mut builder = winit::event_loop::EventLoop::builder();
    // OxyBrush puts its own menus in the macOS menu bar (RFC 0028).
    #[cfg(target_os = "macos")]
    {
        use winit::platform::macos::EventLoopBuilderExtMacOS;
        builder.with_default_menu(false);
    }

    #[cfg(target_os = "linux")]
    {
        use winit::platform::wayland::EventLoopBuilderExtWayland;
        use winit::platform::x11::EventLoopBuilderExtX11;

        let has_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
        let has_x11 = std::env::var_os("DISPLAY").is_some();

        let choice = match backend_choice {
            BackendChoice::X11 => BackendChoice::X11,
            BackendChoice::Wayland => BackendChoice::Wayland,
            BackendChoice::Auto => {
                if has_wayland && has_x11 {
                    if let Some(tablet_name) = detect_linux_tablet() {
                        log::info!(
                            "Detected graphics tablet ({tablet_name}). Defaulting to X11/XWayland backend for full pen/tablet support."
                        );
                        BackendChoice::X11
                    } else {
                        BackendChoice::Auto
                    }
                } else {
                    BackendChoice::Auto
                }
            }
        };

        match choice {
            BackendChoice::X11 => {
                if has_x11 {
                    log::info!("Configuring event loop for X11 backend");
                    builder.with_x11();
                } else {
                    log::warn!("X11 backend requested, but DISPLAY is not set; proceeding with default");
                }
            }
            BackendChoice::Wayland => {
                if has_wayland {
                    log::info!("Configuring event loop for Wayland backend");
                    builder.with_wayland();
                } else {
                    log::warn!("Wayland backend requested, but WAYLAND_DISPLAY is not set; proceeding with default");
                }
            }
            BackendChoice::Auto => {}
        }
    }

    run(builder, files, auto, link_launch);
}

/// Builds the event loop from `builder` and runs the app (shared by desktop and Android).
fn run(
    mut builder: winit::event_loop::EventLoopBuilder<()>,
    mut files: Vec<PathBuf>,
    auto: app::AutoRun,
    link_launch: bool,
) {
    let _ = link_launch;
    // Read the listener preference before taking the receiver lock or
    // forwarding an explicit --link launch. Reuse the settings in App.
    let settings_path = if auto.screenshot.is_none() { settings::Settings::default_path() } else { None };
    let loaded = settings_path.as_deref().and_then(settings::Settings::load);
    let registration = if auto.screenshot.is_none() && !auto.demo && loaded.as_ref().is_none_or(|s| s.bridge_listen) {
        let outgoing = (link_launch && files.len() == 1 && bridge::is_manifest(&files[0])).then(|| files[0].as_path());
        bridge::Inbox::register(outgoing)
    } else {
        Ok(bridge::Registration::OtherWindow)
    };
    if matches!(registration, Ok(bridge::Registration::Forwarded)) {
        return;
    }
    let log_path = support::init_logging();
    let bridge_inbox = match registration {
        Ok(bridge::Registration::Receiver(inbox)) => Some(inbox),
        Ok(_) => None,
        Err(error) => {
            log::warn!("bridge inbox unavailable: {error}");
            None
        }
    };
    let event_loop = match builder.build() {
        Ok(e) => e,
        Err(e) => {
            log::error!("could not create event loop: {e}");
            std::process::exit(1);
        }
    };
    if (auto.screenshot.is_some() || auto.demo) && files.len() > 1 {
        files.truncate(1);
    }
    let mut app = app::App::new(files, auto, log_path, loaded);
    app.set_event_proxy(event_loop.create_proxy());
    app.bridge_inbox = bridge_inbox;
    if let Err(e) = event_loop.run_app(&mut app) {
        log::error!("event loop failed: {e}");
        std::process::exit(1);
    }
}

/// Android start (called from the meadow-android crate's `android_main`). Settings, autosaves and the
/// log live in the app's private storage; projects go to the shared Meadow Sculpt folder.
#[cfg(target_os = "android")]
pub fn android_run(android: winit::platform::android::activity::AndroidApp) {
    use winit::platform::android::EventLoopBuilderExtAndroid;
    dialogs::set_android_dirs(android.internal_data_path(), android.external_data_path());
    let mut builder = winit::event_loop::EventLoop::builder();
    builder.with_android_app(android);
    let auto = app::AutoRun { layout: Some(settings::UiLayout::Touch), ..app::AutoRun::default() };
    run(builder, Vec::new(), auto, false);
}
