fn main() {
    if cfg!(target_os = "windows") {
        let ver = env!("CARGO_PKG_VERSION");
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("CompanyName", "JavDB Desktop Contributors");
        res.set("FileDescription", "JavDB Desktop - Windows Native Client");
        res.set("ProductName", "JavDB Desktop");
        res.set("InternalName", "javdb-desktop");
        res.set("OriginalFilename", "javdb-desktop.exe");
        res.set(
            "LegalCopyright",
            "Copyright (C) 2026 JavDB Desktop Contributors (MIT)",
        );
        res.set(
            "Comments",
            "Unofficial third-party JavDB desktop client (Rust + egui)",
        );
        res.set("ProductVersion", ver);
        res.set("FileVersion", ver);
        let _ = res.compile();
    }
    println!("cargo:rerun-if-changed=assets/icon.ico");
}
