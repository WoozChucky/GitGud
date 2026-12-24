//! The build script of all programs the installer puts next to `gitgud.exe`.

use std::env::var;

fn main() {
    println!("cargo:rerun-if-changed=../helper-build.rs");
    println!("cargo:rerun-if-changed=../helper.rc");
    // The Visual C++ runtime is not part of Windows, so carry it along.
    static_vcruntime::metabuild();
    // The version in the file tells whether an update replaced it.
    let package = |value| var(format!("CARGO_PKG_{value}")).unwrap();
    let values = [
        format!("NAME=\"{}\"", package("NAME")),
        format!("VERSION=\"{}\"", package("VERSION")),
        ["NUMBERS=", &["VERSION_MAJOR", "VERSION_MINOR", "VERSION_PATCH"].map(package).join(","), ",0"]
            .concat(),
    ];
    embed_resource::compile("../helper.rc", values).manifest_required().unwrap();
}
