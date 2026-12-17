fn main() {
    let config = slint_build::CompilerConfiguration::new()
        .embed_resources(slint_build::EmbedResourcesKind::EmbedFiles);
    slint_build::compile_with_config("ui/setup.slint", config).expect("ошибка в ui/setup.slint");

    // версия берётся из корневого Cargo.toml, чтобы не разъезжалась с программой
    let manifest = std::fs::read_to_string("../Cargo.toml").unwrap_or_default();
    let version = manifest
        .lines()
        .find_map(|l| l.trim().strip_prefix("version = \"")?.strip_suffix('"'))
        .unwrap_or("0.0.0")
        .to_string();
    println!("cargo:rustc-env=SC_VERSION={version}");
    println!("cargo:rerun-if-changed=../Cargo.toml");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../assets/icon.ico");
        res.set("ProductName", "SC Client");
        res.set("FileDescription", "SC Client Setup");
        res.set("CompanyName", "hugeneq");
        res.set("LegalCopyright", "hugeneq");
        res.compile().expect("не удалось вшить значок в exe");
    }
    println!("cargo:rerun-if-changed=../assets/icon.ico");
}
