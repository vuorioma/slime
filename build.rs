//! Puts resources/icon.ico in the executable for Windows, as resource 1.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=resources/icon.ico");
    // The system that it is built for, which need not be the one that builds it.
    if std::env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }
    let mut resource = winresource::WindowsResource::new();
    resource.set_icon("resources/icon.ico");
    resource.compile().expect("the icon should compile");
}
