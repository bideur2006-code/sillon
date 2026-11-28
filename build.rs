fn main() {
    println!("cargo:rerun-if-changed=build/icon.ico");
    // icône et informations du programme Windows
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("build/icon.ico").set("ProductName", "Sillon").set("FileDescription", "Sillon");
        if std::env::var("HOST").is_ok_and(|h| !h.contains("windows")) {
            resource.set_windres_path("x86_64-w64-mingw32-windres").set_ar_path("x86_64-w64-mingw32-ar");
        }
        if let Err(e) = resource.compile() {
            panic!("ressources Windows : {e}");
        }
    }
}
