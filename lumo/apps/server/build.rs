fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var_os("CARGO_FEATURE_WEBUI").is_some() {
        let dist = std::path::Path::new("../web/dist");
        assert!(
            dist.join("index.html").is_file(),
            "Build WebUI with pnpm run bundle:server"
        );
        println!("cargo:rerun-if-changed={}", dist.display());
    }
}
