#![allow(clippy::disallowed_methods, reason = "build scripts are exempt")]

#[cfg(not(test))]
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
        println!("cargo:rerun-if-changed=editor_commands.m");
        cc::Build::new()
            .file("html/service.m")
            .file("editor_commands.m")
            .flag("-fobjc-arc")
            .compile("zed_ios_native");
        println!("cargo:rustc-link-lib=framework=Foundation");
        println!("cargo:rustc-link-lib=framework=JavaScriptCore");
        println!("cargo:rustc-link-lib=framework=UIKit");
    }
    if std::env::var("TARGET").is_ok_and(|target| target.ends_with("-ios-sim")) {
        let root = env!("CARGO_MANIFEST_DIR");
        println!("cargo:rerun-if-changed=simulator.plist");
        for argument in simulator_link_args(root) {
            println!("cargo:rustc-link-arg={argument}");
        }
    }
}

fn simulator_link_args(root: &str) -> [String; 3] {
    // Clang splits -Wl arguments at every comma, including those in the checkout path.
    [
        "-Wl,-sectcreate,__TEXT,__entitlements".into(),
        "-Xlinker".into(),
        format!("{root}/simulator.plist"),
    ]
}

#[test]
fn simulator_entitlements_path_is_one_linker_argument() {
    let arguments = simulator_link_args("/tmp/Code, Duo");
    assert!(arguments.ends_with(&["-Xlinker".into(), "/tmp/Code, Duo/simulator.plist".into()]));
}
