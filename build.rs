fn main() {
    println!("cargo:rerun-if-changed=assets");
    if std::env::var("CARGO_CFG_WINDOWS").is_err() {
        return;
    }
    let mut r = winresource::WindowsResource::new();
    r.set_icon("assets/nubi.ico").set("ProductName", "NUBI").set("FileDescription", "NUBI").set("LegalCopyright", "MIT, numbfede");
    r.set_manifest(include_str!("assets/nubi.manifest"));
    r.compile().expect("resources");
}
