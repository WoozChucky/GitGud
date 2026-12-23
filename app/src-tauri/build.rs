fn main() {
    for frontend_asset in ["../frontend/generated/gitgud-ui.js", "../frontend/generated/gitgud-ui.css"] {
        println!("cargo:rerun-if-changed={frontend_asset}");
        assert!(
            std::path::Path::new(frontend_asset).is_file(),
            "Frontend asset {frontend_asset} missing. Run `npm ci` and `npm run build:frontend` from the repository root before building the app."
        );
    }
    tauri_build::build()
}
