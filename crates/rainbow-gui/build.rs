fn main() {
    // Embed the rainbow .ico as the Windows exe icon (windres from mingw-w64).
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap();
        let out = std::env::var("OUT_DIR").unwrap();
        let ico = format!("{manifest}/../../assets/branding/rainbow.ico");
        let rc_path = format!("{out}/app.rc");
        // windres wants forward slashes
        let ico_rc = ico.replace('\\', "/");
        std::fs::write(&rc_path, format!("1 ICON \"{ico_rc}\"\n")).unwrap();
        println!("cargo:rerun-if-changed=../../assets/branding/rainbow.ico");
        let obj = format!("{out}/app.res.o");
        let status = std::process::Command::new("x86_64-w64-mingw32-windres")
            .args([&rc_path, "-O", "coff", "-o", &obj])
            .status();
        match status {
            Ok(s) if s.success() => {
                println!("cargo:rustc-link-arg={obj}");
            }
            Ok(s) => println!("cargo:warning=windres failed with {s}; exe icon not embedded"),
            Err(e) => println!("cargo:warning=could not run windres ({e}); exe icon not embedded"),
        }
    }
}
