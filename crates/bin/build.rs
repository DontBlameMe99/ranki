//! Embeds the app icon in the Windows executable, which is what Explorer, the
//! Start menu and a pinned taskbar entry show.

#[cfg(windows)]
use std::process;

#[cfg(windows)]
fn embed_icon() {
    let icon = "../../assets/icons/ranki.ico";
    println!("cargo:rerun-if-changed={icon}");
    let mut resource = winresource::WindowsResource::new();
    resource.set_icon(icon);
    if let Err(error) = resource.compile() {
        eprintln!("ranki: cannot embed the app icon: {error}");
        process::exit(1);
    }
}

fn main() {
    #[cfg(windows)]
    embed_icon();
}
