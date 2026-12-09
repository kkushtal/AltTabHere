//! Adds the icon and version details. This fork runs as a normal app (no UAC prompt):
//! it still sees Alt+Tab over regular windows, and the user's apps are not elevated.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    let mut resource = winresource::WindowsResource::new();
    resource.set_icon("assets/icon.ico");
    resource.set("ProductName", "(Alt)TabHere");
    resource.set("FileDescription", "(Alt)TabHere");
    resource.compile().expect("the Windows SDK resource compiler is required");
    // Load system DLLs from System32 only, never from the folder of the exe.
    println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
}
