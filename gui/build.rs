// Integre le manifeste Windows (style moderne des boutons + DPI) sans dependance externe.
fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}\\app.manifest", dir);
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=../tmnf-steam.ps1");
}
