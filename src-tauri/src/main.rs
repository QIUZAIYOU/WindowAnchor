// WindowAnchor is a tray/desktop program. Never attach or open a console, in release or local builds.
#![windows_subsystem = "windows"]

fn main() {
    window_anchor_lib::run();
}
