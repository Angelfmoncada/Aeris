// Release builds have no console window on Windows. Do not remove.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![forbid(unsafe_code)]

fn main() {
    if let Err(error) = aeris_desktop_lib::run() {
        eprintln!("Aeris could not start: {error}");
        std::process::exit(1);
    }
}
