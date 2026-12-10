fn main() {
    // Same rule as the app: Cupertino on macOS, Fluent elsewhere; SLINT_STYLE overrides.
    let style = match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("macos") => "cupertino",
        _ => "fluent",
    };
    let config = slint_build::CompilerConfiguration::new()
        .with_style(std::env::var("SLINT_STYLE").unwrap_or_else(|_| style.to_string()));
    slint_build::compile_with_config("ui/reference.slint", config).expect("Slint build failed");
}
