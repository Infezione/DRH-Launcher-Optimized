fn main() {
    println!("cargo:rerun-if-env-changed=DRHL_UPDATE_ENDPOINT");
    println!("cargo:rerun-if-env-changed=DRHL_UPDATE_PUBLIC_KEY");
    println!("cargo:rerun-if-changed=assets/icons/app-icon.ico");
    println!("cargo:rerun-if-changed=ui-web");

    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        winresource::WindowsResource::new()
            .set_icon("assets/icons/app-icon.ico")
            .set("CompanyName", "Tutez")
            .set(
                "Comments",
                "Installs, updates, configures, and launches Dungeon Rampage Haxe.",
            )
            .set("FileDescription", "DRH Launcher")
            .set("InternalName", "DRH-Launcher.exe")
            .set("LegalCopyright", "Copyright (c) Tutez")
            .set("OriginalFilename", "DRH-Launcher.exe")
            .set("ProductName", "DRH Launcher")
            .compile()
            .expect("failed to embed Windows resources");
    }
}
