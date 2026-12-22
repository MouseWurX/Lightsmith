// Puts the app icon (crates/app/assets/lightsmith.ico) into lightsmith.exe on Windows, so Explorer, the Start menu
// shortcut, the taskbar and Installed apps all show it. Other systems take the icon from the window (src/main.rs).
fn main() {
    println!("cargo:rerun-if-changed=assets/lightsmith.ico");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/lightsmith.ico");
        res.set("FileDescription", "Lightsmith");
        res.set("ProductName", "Lightsmith");
        res.compile().expect("couldn't put the icon into lightsmith.exe");
    }
}
