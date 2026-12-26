fn main() {
    // Pick the platform-matching widget style at build time: Fluent on Windows and
    // Linux, Cupertino on macOS. (`SLINT_STYLE` still overrides it for experiments.)
    let style = match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("macos") => "cupertino",
        _ => "fluent",
    };
    let config = slint_build::CompilerConfiguration::new()
        .with_style(std::env::var("SLINT_STYLE").unwrap_or_else(|_| style.to_string()));
    slint_build::compile_with_config("ui/app.slint", config).expect("the interface compiles");
}
