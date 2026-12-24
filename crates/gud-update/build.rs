//! Takes the key and the address of the feed from the file `tauri build` signs
//! with, so that there is only one place for them.

use serde_json::Value;

const FILE: &str = "../../app/src-tauri/tauri.conf.json";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={FILE}");
    // What `tauri build --config` puts on top of the file.
    println!("cargo:rerun-if-env-changed=TAURI_CONFIG");
    let file = std::fs::read_to_string(FILE).expect("tauri.conf.json is missing");
    let file: Value = serde_json::from_str(&file).expect("tauri.conf.json is damaged");
    let on_top = std::env::var("TAURI_CONFIG").ok();
    let on_top: Value =
        on_top.map(|text| serde_json::from_str(&text).expect("TAURI_CONFIG is damaged")).unwrap_or_default();
    let test = std::env::var_os("CARGO_FEATURE_TEST_FEED").is_some();

    for (variable, place) in
        [("GUD_UPDATE_KEY", "/plugins/updater/pubkey"), ("GUD_UPDATE_FEED", "/plugins/updater/endpoints/0")]
    {
        let own = file.pointer(place).and_then(Value::as_str);
        let own = own.unwrap_or_else(|| panic!("tauri.conf.json has no {place}"));
        let used = on_top.pointer(place).and_then(Value::as_str).unwrap_or(own);
        assert!(test || used == own, "{place} may only be replaced with the feature test-feed");
        println!("cargo:rustc-env={variable}={used}");
        assert!(
            test || variable != "GUD_UPDATE_FEED" || used.starts_with("https://"),
            "the feed has to use https"
        );
    }
}
