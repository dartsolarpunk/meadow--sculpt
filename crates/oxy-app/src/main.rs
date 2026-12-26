//! Meadow Sculpt (built on OxyBrush): desktop entry point.

// Release builds on Windows are GUI apps: no console window.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

fn main() {
    oxy_app::desktop_main();
}
