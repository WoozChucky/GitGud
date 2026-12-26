use std::env::var;

fn main() {
    println!("cargo:rerun-if-changed=resources/gitgud.rc");
    println!("cargo:rerun-if-changed=../src-tauri/icons/icon.ico");
    // The Visual C++ runtime is not part of Windows, so carry it along.
    static_vcruntime::metabuild();
    let package = |value| var(format!("CARGO_PKG_{value}")).unwrap();
    let numbers = ["VERSION_MAJOR", "VERSION_MINOR", "VERSION_PATCH"].map(package).join(",");
    let values = [format!("VERSION=\"{}\"", package("VERSION")), format!("NUMBERS={numbers},0")];
    // The manifest is GPUI's: with a second one the program does not link.
    embed_resource::compile("resources/gitgud.rc", values).manifest_required().unwrap();
}
