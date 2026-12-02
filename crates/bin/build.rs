//! Embeds the app icon in the Windows executable, which is what Explorer, the
//! Start menu and a pinned taskbar entry show.

use std::env;
use std::process;

fn main() {
    let icon = "../../assets/icons/ranki.ico";
    println!("cargo:rerun-if-changed={icon}");
    // The build script runs on the host, so the target is what decides.
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut resource = winresource::WindowsResource::new();
    resource.set_icon(icon);
    if let Err(error) = resource.compile() {
        eprintln!("ranki: cannot embed the app icon: {error}");
        process::exit(1);
    }
}
