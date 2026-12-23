include!("../assets/icon.rs");

fn main() {
    // The tests look for elements by name, which takes more information than a release needs.
    let testable = std::env::var("PROFILE").is_ok_and(|profile| profile == "debug");
    let config = slint_build::CompilerConfiguration::new().with_debug_info(testable);
    slint_build::compile_with_config("ui/app.slint", config).unwrap();
    give_icon("../assets/night.ico");
}
