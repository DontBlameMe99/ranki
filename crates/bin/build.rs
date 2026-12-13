use std::env;
use std::process;

fn main() {
    let icon = "../../assets/icons/ranki.ico";
    println!("cargo:rerun-if-changed={icon}");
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
