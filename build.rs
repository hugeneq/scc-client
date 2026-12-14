fn main() {
    // иконки вшиваются в exe, иначе на другом компьютере их не будет
    let config = slint_build::CompilerConfiguration::new()
        .embed_resources(slint_build::EmbedResourcesKind::EmbedFiles);
    slint_build::compile_with_config("ui/app.slint", config).expect("ошибка в ui/app.slint");
}
