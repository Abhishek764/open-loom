//! Embeds the icon and version information into open-loom.exe.
//! Needs a resource compiler: rc.exe with MSVC, windres with GNU. Without one the
//! build continues and the exe falls back to the default icon.

fn main() {
    println!("cargo:rerun-if-changed=../assets/open-loom.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon("../assets/open-loom.ico")
        .set("ProductName", "Open Loom")
        .set("FileDescription", "Open Loom screen recorder")
        .set("CompanyName", "Open Loom contributors")
        .set("LegalCopyright", "MIT License");
    if let Err(e) = res.compile() {
        println!("cargo:warning=icon not embedded ({e}); install a resource compiler to embed it");
    }
}
