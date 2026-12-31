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
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "WindowAnchor");
        res.set("FileDescription", "WindowAnchor 安装程序");
        res.compile().expect("embed installer icon resource");
    }
}
