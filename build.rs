fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/logo/app-icon.ico");

    // Icono y nombre del .exe.
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/logo/app-icon.ico");
        res.set("ProductName", "Rust’n’Roll");
        res.set("FileDescription", "Rust’n’Roll");
        if let Err(err) = res.compile() {
            panic!("no se pudo incrustar el icono de Windows: {err}");
        }
    }
}
