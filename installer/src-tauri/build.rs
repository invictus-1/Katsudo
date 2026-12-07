//! Embeds the freshly built Katsudō (compressed) and its version into the installer.
//! Build the app first (`npx tauri build --no-bundle` at the repo root); `npm run setup` does both.

use std::path::PathBuf;

fn main() {
    tauri_build::build();
    // Load the setup's own DLL imports from System32 only, never from the folder it was run from
    // (usually Downloads), so a planted DLL there can't ride along. 0x800 is
    // LOAD_LIBRARY_SEARCH_SYSTEM32; main() sets the same for DLLs loaded later.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    }

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    let exe = std::env::var("KATSUDO_PAYLOAD")
        .map(PathBuf::from)
        .unwrap_or_else(|_| root.join("src-tauri").join("target").join("release").join("katsudo.exe"));
    println!("cargo:rerun-if-changed={}", exe.display());
    println!("cargo:rerun-if-env-changed=KATSUDO_PAYLOAD");
    let bytes = std::fs::read(&exe).unwrap_or_else(|e| panic!("build Katsudō first: {} ({e})", exe.display()));
    let packed = miniz_oxide::deflate::compress_to_vec(&bytes, 10);
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("katsudo.exe.deflate");
    std::fs::write(&out, &packed).unwrap();

    // The licence texts, installed beside the app.
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    for (file, packed) in [("LICENSE", "license.deflate"), ("ADDITIONAL-TERMS.md", "terms.deflate"), ("licenses/libraries.txt", "libraries.deflate")] {
        let file = root.join(file);
        println!("cargo:rerun-if-changed={}", file.display());
        let text = std::fs::read(&file).unwrap_or_else(|e| panic!("{} ({e})", file.display()));
        std::fs::write(out.join(packed), miniz_oxide::deflate::compress_to_vec(&text, 10)).unwrap();
    }

    let conf = root.join("src-tauri").join("tauri.conf.json");
    println!("cargo:rerun-if-changed={}", conf.display());
    let conf: serde_json::Value = serde_json::from_slice(&std::fs::read(&conf).unwrap()).unwrap();
    println!("cargo:rustc-env=KATSUDO_VERSION={}", conf["version"].as_str().unwrap_or("0.0.0"));
    println!("cargo:rustc-env=KATSUDO_SIZE={}", bytes.len());
}
