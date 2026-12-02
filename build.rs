fn main() {
    let config = slint_build::CompilerConfiguration::new().with_style("fluent".into());
    if let Err(err) = slint_build::compile_with_config("ui/app.slint", config) {
        eprintln!("Slint UI compilation failed: {err}");
        std::process::exit(1);
    }
}
