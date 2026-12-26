fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    let mut r = winresource::WindowsResource::new();
    r.set_icon("assets/icon.ico");
    r.set("FileDescription", "RustTask");
    r.set("ProductName", "RustTask");
    if let Err(e) = r.compile() {
        // Only the icon and version details are lost without the resource compiler.
        println!("cargo:warning=no icon embedded: {e}");
    }
}
