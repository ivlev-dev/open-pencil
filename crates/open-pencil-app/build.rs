fn main() -> Result<(), slint_build::CompileError> {
    // Element debug info is needed by the headless `i-slint-backend-testing` element API; keep it
    // out of release builds.
    let debug_info = std::env::var("PROFILE").as_deref() != Ok("release");
    let config = slint_build::CompilerConfiguration::new()
        .with_style("material".into())
        .with_edition((1, 19))
        .with_debug_info(debug_info);
    slint_build::compile_with_config("ui/app.slint", config)
}
