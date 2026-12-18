//! The Windows executable's icon, `icon/icon.ico` (rendered from `icon/icon.svg`). Its windows
//! are given the same icon at run time (`src/icon.rs`).

fn main() {
    let ico = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("icon/icon.ico");
    println!("cargo:rerun-if-changed={}", ico.display());
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let rc = out.join("launcher.rc");
    let path = ico.display().to_string().replace('\\', "/");
    std::fs::write(&rc, format!("1 ICON \"{path}\"\n")).unwrap();
    embed_resource::compile(&rc, embed_resource::NONE)
        .manifest_optional()
        .unwrap();
}
