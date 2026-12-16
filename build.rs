fn main() {
    // иконки вшиваются в exe, иначе на другом компьютере их не будет
    let config = slint_build::CompilerConfiguration::new()
        .embed_resources(slint_build::EmbedResourcesKind::EmbedFiles);
    slint_build::compile_with_config("ui/app.slint", config).expect("ошибка в ui/app.slint");

    // значок программы и сведения о ней (видны в «Свойствах» файла и в диспетчере задач)
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "SC Client");
        res.set("FileDescription", "SC Client");
        res.set("CompanyName", "hugeneq");
        res.set("LegalCopyright", "hugeneq");
        res.compile().expect("не удалось вшить значок в exe");
    }
    println!("cargo:rerun-if-changed=assets/icon.ico");
}
