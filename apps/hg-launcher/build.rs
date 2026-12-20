fn main() {
    #[cfg(windows)]
    {
        if std::path::Path::new("../../build/icon.ico").exists() {
            let mut res = winres::WindowsResource::new();
            res.set_icon("../../build/icon.ico");
            res.set("ProductName", "HG-Launcher");
            res.set(
                "FileDescription",
                "HG-Launcher — Native Rust HG Platform by HATTODI",
            );
            res.set("LegalCopyright", "© 2026 HATTODI. All Rights Reserved.");
            if let Err(e) = res.compile() {
                println!("cargo:warning=winres compile failed: {}", e);
            }
        }
    }
}
