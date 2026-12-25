//! Puts resources/icon.ico in the executable, as resource 1.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=resources/icon.ico");
    let mut resource = winresource::WindowsResource::new();
    resource.set_icon("resources/icon.ico");
    resource.compile().expect("the icon should compile");
}
