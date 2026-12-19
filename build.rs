use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());

    let wasm_js = manifest_dir.join("ui").join("ui_wasm.js");
    let wasm_bg = manifest_dir.join("ui").join("ui_wasm_bg.wasm");

    println!("cargo:rerun-if-changed={}", wasm_js.display());
    println!("cargo:rerun-if-changed={}", wasm_bg.display());

    let js_expr = embed_expr(&wasm_js);
    let bg_expr = embed_expr(&wasm_bg);

    let generated = format!(
        "pub const EMBEDDED_UI_WASM_JS: Option<&'static [u8]> = {js_expr};\n\
         pub const EMBEDDED_UI_WASM_BG: Option<&'static [u8]> = {bg_expr};\n"
    );

    fs::write(out_dir.join("embedded_ui.rs"), generated).expect("failed to write embedded_ui.rs");
}

fn embed_expr(path: &Path) -> String {
    if path.is_file() {
        let escaped = path.to_string_lossy().replace('\\', "/");
        format!("Some(include_bytes!(\"{escaped}\"))")
    } else {
        "None".to_string()
    }
}
