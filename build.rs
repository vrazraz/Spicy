fn main() {
    const PRODUCT_NAME: &str = "Spicy";
    println!("cargo:rustc-env=PRODUCT_NAME={PRODUCT_NAME}");
    #[cfg(windows)]
    {
        const ICON: &str = "assets/favicon.ico";
        println!("cargo:rerun-if-changed={ICON}");
        println!("cargo:rerun-if-changed=Cargo.toml");
        let mut res = winres::WindowsResource::new();
        res.set_icon(ICON);
        // Metadata visible in Explorer → Properties → Details
        res.set(
            "FileDescription",
            &format!("{PRODUCT_NAME} — disk space visualizer"),
        );
        res.set("ProductName", PRODUCT_NAME);
        res.set("InternalName", PRODUCT_NAME);
        res.set("OriginalFilename", concat!(env!("CARGO_PKG_NAME"), ".exe"));
        res.set("LegalCopyright", "MIT");
        res.compile()
            .expect("Failed to embed the Windows icon and version information");
    }
}
