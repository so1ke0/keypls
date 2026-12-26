fn main() {
    if std::env::var("TARGET").is_ok_and(|t| !t.ends_with("windows-msvc")) {
        return;
    }
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg=/MANIFESTINPUT:{dir}/app.manifest");
}
