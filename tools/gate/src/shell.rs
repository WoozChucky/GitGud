//! The program that runs in the terminal of GitGud during the measurement. It
//! gives back at once what is typed, writes it down, and prints without end
//! while a file called `flood` is there.

use std::io::{Read, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use windows::Win32::System::Console::*;

pub fn run(folder: &Path) {
    unsafe {
        if let Ok(input) = GetStdHandle(STD_INPUT_HANDLE) {
            let _ = SetConsoleMode(input, ENABLE_VIRTUAL_TERMINAL_INPUT);
        }
        if let Ok(output) = GetStdHandle(STD_OUTPUT_HANDLE) {
            let _ = SetConsoleMode(
                output,
                ENABLE_PROCESSED_OUTPUT | ENABLE_WRAP_AT_EOL_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING,
            );
        }
    }
    let id = std::process::id();
    let typed = folder.join("typed");
    let _ = std::fs::write(&typed, "");
    let out = Arc::new(Mutex::new(std::io::stdout()));
    print(&out, b"ready\r\n> ");
    let _ = std::fs::write(folder.join("shell"), id.to_string());
    let echo = out.clone();
    std::thread::spawn(move || {
        let Ok(mut file) = std::fs::File::options().append(true).open(typed) else { return };
        let (mut input, mut room) = (std::io::stdin().lock(), [0; 4096]);
        while let Ok(count @ 1..) = input.read(&mut room) {
            let _ = file.write_all(&room[..count]);
            print(&echo, &room[..count]);
        }
        std::process::exit(0);
    });
    let flood = folder.join("flood");
    let mut seed = 1u64;
    loop {
        if !flood.exists() {
            std::thread::sleep(Duration::from_millis(10));
            continue;
        }
        // Lines as wide as the window, letters that change, eight colours each.
        let columns = columns().saturating_sub(1).max(16);
        let mut block = String::new();
        for _ in 0..50 {
            for column in 0..columns {
                if column % (columns / 8) == 0 {
                    block.push_str(&format!("\x1b[{}m", 31 + (seed >> 20) % 7));
                }
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                block.push(char::from(b'!' + ((seed >> 33) % 90) as u8));
            }
            block.push_str("\r\n");
        }
        print(&out, block.as_bytes());
    }
}

fn print(out: &Mutex<std::io::Stdout>, text: &[u8]) {
    if let Ok(mut out) = out.lock() {
        let _ = out.write_all(text).and_then(|()| out.flush());
    }
}

fn columns() -> usize {
    let mut info = CONSOLE_SCREEN_BUFFER_INFO::default();
    unsafe {
        if let Ok(output) = GetStdHandle(STD_OUTPUT_HANDLE) {
            let _ = GetConsoleScreenBufferInfo(output, &mut info);
        }
    }
    info.dwSize.X.max(80) as usize
}
