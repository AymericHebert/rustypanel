fn main() {
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        println!("cargo:rerun-if-changed=assets/layers.ico");
        winresource::WindowsResource::new()
            .set_icon("assets/layers.ico")
            .compile()
            .unwrap();
    }
}
