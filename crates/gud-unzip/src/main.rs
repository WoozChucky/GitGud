//! `gud-unzip.exe <archive.zip> <dest-dir>` - the installer-facing CLI
//! wrapper (Phase 6 part 6n). Exit codes: 0 extracted,
//! 1 archive/I-O error, 2 bad usage. The NSIS hook ExecWait's this and
//! treats any non-zero exit as "bundled git unavailable" (non-fatal:
//! the app falls back to a system git).

use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 2 {
        eprintln!("usage: gud-unzip.exe <archive.zip> <dest-dir>");
        return ExitCode::from(2);
    }
    match gud_unzip::extract(Path::new(&args[0]), Path::new(&args[1])) {
        Ok(count) => {
            eprintln!("gud-unzip: extracted {count} entries");
            ExitCode::SUCCESS
        }
        // Non-zero exits: the NSIS hook treats them as "bundled git
        // unavailable" and keeps the install going (system git fallback).
        Err(e) => {
            eprintln!("gud-unzip: {e}");
            ExitCode::from(1)
        }
    }
}
