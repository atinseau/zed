#![allow(clippy::disallowed_methods, reason = "build scripts are exempt")]

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("ios") {
        for file in ["service.m", "service.js", "build.mjs", "package-lock.json"] {
            println!("cargo:rerun-if-changed=html/{file}");
        }
        let output = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("Cargo OUT_DIR"))
            .join("html.js");
        let status = std::process::Command::new("node")
            .current_dir("html")
            .arg("build.mjs")
            .arg(output)
            .status()
            .expect("Node is required to build the HTML service");
        assert!(status.success(), "Run npm ci in crates/zed_ios/html");
        cc::Build::new()
            .file("html/service.m")
            .flag("-fobjc-arc")
            .compile("zed_html_service");
        println!("cargo:rustc-link-lib=framework=Foundation");
        println!("cargo:rustc-link-lib=framework=JavaScriptCore");
    }
    if std::env::var("TARGET").is_ok_and(|t| t.ends_with("-ios-sim")) {
        let root = env!("CARGO_MANIFEST_DIR");
        println!("cargo:rerun-if-changed=simulator.plist");
        println!(
            "cargo:rustc-link-arg=-Wl,-sectcreate,__TEXT,__entitlements,{root}/simulator.plist"
        );
    }
}
