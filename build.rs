//! Adds the icon, version details and the administrator manifest.
//!
//! The switch itself runs elevated on purpose: a background process cannot move
//! or resize the window of another elevated app (Kaspersky and its kind), so
//! windows that end up at the -32000 tray position could not be brought back.
//! With the same integrity level the rescue works.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    let mut resource = winresource::WindowsResource::new();
    resource.set_icon("assets/icon.ico");
    resource.set("ProductName", "(Alt)TabHere");
    resource.set("FileDescription", "(Alt)TabHere");
    resource.set_manifest(include_str!("app.manifest"));
    resource.compile().expect("the Windows SDK resource compiler is required");
    // Load system DLLs from System32 only, never from the folder of the exe.
    println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
}
