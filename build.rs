/// Clé de l'application Discogs : jamais dans le code source. `build/paquets.sh` la lit dans
/// ~/.config/sillon-compilation/discogs.env et la passe par les variables d'environnement.
/// Elle est brouillée dans le programme (elle n'apparaît pas en clair, sans être secrète pour
/// autant : quelqu'un de motivé peut toujours la retrouver).
fn discogs_key() {
    println!("cargo:rerun-if-env-changed=SILLON_DISCOGS_CLE");
    println!("cargo:rerun-if-env-changed=SILLON_DISCOGS_SECRET");
    let key = std::env::var("SILLON_DISCOGS_CLE").unwrap_or_default();
    let secret = std::env::var("SILLON_DISCOGS_SECRET").unwrap_or_default();
    let scramble = |s: &str| -> Vec<u8> { s.bytes().enumerate().map(|(i, b)| b ^ (0xA5u8.wrapping_add((i as u8).wrapping_mul(31)))).collect() };
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap_or_default()).join("discogs_app.rs");
    let code = if key.trim().is_empty() || secret.trim().is_empty() {
        "const APP: Option<(&[u8], &[u8])> = None;\n".to_owned()
    } else {
        format!("const APP: Option<(&[u8], &[u8])> = Some((&{:?}, &{:?}));\n", scramble(key.trim()), scramble(secret.trim()))
    };
    std::fs::write(out, code).expect("écriture de discogs_app.rs");
}

fn main() {
    println!("cargo:rerun-if-changed=build/icon.ico");
    discogs_key();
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
