#[cfg(target_os = "ios")]
mod ios;
#[cfg(target_os = "ios")]
mod languages;
#[cfg(target_os = "ios")]
mod ssh;
#[cfg(target_os = "ios")]
mod storage;

#[cfg(target_os = "ios")]
fn main() -> anyhow::Result<()> {
    ios::run()
}

#[cfg(not(target_os = "ios"))]
fn main() {
    eprintln!("Use the aarch64-apple-ios-sim target.");
}
