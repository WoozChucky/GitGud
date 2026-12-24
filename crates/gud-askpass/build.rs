fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // The Visual C++ runtime is not part of Windows, so carry it along.
    static_vcruntime::metabuild();
}
