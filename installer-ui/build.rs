use std::fs;
use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    println!("cargo:rerun-if-changed=assets/payload.exe");
    let src = manifest.join("assets").join("payload.exe");
    let dst = out.join("payload.exe");
    if src.is_file() {
        fs::copy(&src, &dst).expect("copy payload.exe");
    } else {
        fs::write(&dst, []).expect("write empty payload placeholder");
    }
}
