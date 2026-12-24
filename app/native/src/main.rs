// Without a console window, except while developing.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let code = gitgud_native::start::run();
    // What still runs on another thread must not keep the program.
    std::process::exit(code);
}
