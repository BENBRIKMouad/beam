include!("../assets/icon.rs");

fn main() {
    // The tests look for elements by name, which takes more information than a release needs.
    let testable = std::env::var("PROFILE").is_ok_and(|profile| profile == "debug");
    // All languages are in the program. One text means the same everywhere, so it is translated once.
    let config = slint_build::CompilerConfiguration::new()
        .with_debug_info(testable)
        .with_bundled_translations("lang")
        .with_default_translation_context(slint_build::DefaultTranslationContext::None);
    slint_build::compile_with_config("ui/app.slint", config).unwrap();
    give_icon("../assets/night.ico");
}
