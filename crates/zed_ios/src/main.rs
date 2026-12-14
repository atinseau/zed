#[cfg(any(target_os = "ios", test))]
mod agent_context;
#[cfg(any(target_os = "ios", test))]
mod agent_review;
#[cfg(any(target_os = "ios", test))]
mod agent_search;
#[cfg(any(target_os = "ios", test))]
mod agent_stream;
#[cfg(any(target_os = "ios", test))]
mod agent_tools;
#[cfg(any(target_os = "ios", test))]
mod buffer_find;
#[cfg(any(target_os = "ios", test))]
mod git_listing;
#[cfg(target_os = "ios")]
mod ios;
#[cfg(target_os = "ios")]
mod languages;
#[cfg(any(target_os = "ios", test))]
mod markdown_link;
#[cfg(any(target_os = "ios", test))]
mod message_queue;
#[cfg(any(target_os = "ios", test))]
mod notebook_file;
#[cfg(any(target_os = "ios", test))]
mod prediction_text;
#[cfg(any(target_os = "ios", test))]
mod project_search;
#[cfg(any(target_os = "ios", test))]
mod raster;
#[cfg(any(target_os = "ios", target_os = "macos"))]
mod source_control;
#[cfg(target_os = "ios")]
mod ssh;
#[cfg(target_os = "ios")]
mod storage;
#[cfg(any(target_os = "ios", test))]
mod thread_store;
#[cfg(any(target_os = "ios", test))]
mod shared_thread;
#[cfg(any(target_os = "ios", test))]
mod toml_tools;
#[cfg(any(target_os = "ios", test))]
mod vector;

#[cfg(target_os = "ios")]
fn main() -> anyhow::Result<()> {
    source_control::http::register()?;
    ios::run()
}

#[cfg(target_os = "macos")]
fn main() -> anyhow::Result<()> {
    use std::io::Read;
    source_control::http::register()?;
    if std::env::args().nth(1).as_deref() != Some("--paired-git") {
        anyhow::bail!("Use the aarch64-apple-ios-sim target.");
    }
    use std::os::unix::fs::MetadataExt;
    let metadata = std::fs::metadata(".")?;
    anyhow::ensure!(
        std::env::var("ZED_PROJECT")? == format!("{}:{}", metadata.dev(), metadata.ino()),
        "Projet modifié"
    );
    let request = serde_json::from_reader(std::io::stdin().take(16385))?;
    let result = source_control::execute(std::path::Path::new("."), request)
        .map_err(|error| error.to_string());
    serde_json::to_writer(std::io::stdout(), &result)?;
    Ok(())
}

#[cfg(not(any(target_os = "ios", target_os = "macos")))]
fn main() {
    eprintln!("Use the aarch64-apple-ios-sim target.");
}
