//! Adds the icon and version details. Release builds also ask Windows for administrator rights;
//! debug builds do not, so `cargo test` runs without a prompt (`cargo test --release` does not).

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    let mut resource = winresource::WindowsResource::new();
    resource.set_icon("assets/icon.ico");
    resource.set("ProductName", "(Alt)TabHere");
    resource.set("FileDescription", "(Alt)TabHere");
    resource.compile().expect("the Windows SDK resource compiler is required");
    // Load system DLLs from System32 only, never from the folder of an elevated exe.
    println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    if std::env::var("PROFILE").as_deref() == Ok("release") {
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bins=/MANIFESTUAC:level='requireAdministrator' uiAccess='false'"
        );
    }
}
