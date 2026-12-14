//! Exercise the actual desktop serializer on both sides of the mobile projection.
#[path = "../../zed_ios/src/shared_thread.rs"]
mod mobile;
use agent::SharedThread;
use anyhow::{Result, ensure};

#[test]
fn desktop_to_duo_to_desktop() -> Result<()> {
    let source: SharedThread = serde_json::from_value(serde_json::json!({
        "title":"Minuteur · café 🦀", "version":SharedThread::VERSION,
        "updated_at":"2026-01-03T11:24:30Z",
        "model":{"provider":"unused","model":"untrusted"},
        "messages":[
          {"User":{"id":"a","content":[{"Text":"Corrige "},{"Text":"le minuteur."}]}},
          {"Agent":{"content":[{"Thinking":{"text":"hidden-test-only","signature":null}},{"Text":"Voici le changement."}],"tool_results":{},"reasoning_details":null}},
          {"User":{"id":"b","content":[{"Text":"Et les tests ?"}]}},
          {"Agent":{"content":[{"Text":"Deux tests\nréussis."}],"tool_results":{},"reasoning_details":null}}
        ]
    }))?;
    let frame = source.to_bytes()?;
    let transcript = mobile::decode(&frame)?;
    ensure!(transcript.omitted && transcript.title == "🔗 Minuteur · café 🦀");
    ensure!(
        transcript.turns
            == [
                ("Corrige le minuteur.".into(), "Voici le changement.".into()),
                ("Et les tests ?".into(), "Deux tests\nréussis.".into())
            ]
    );
    let data = mobile::encode(&transcript.title, &transcript.turns)?;
    verify(&data, &transcript)?;
    if let Some(dir) = std::env::var_os("ZED_DUO_EXCHANGE_DIR") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::write(dir.join("desktop.zst"), frame)?;
        for mode in ["local", "mac", "sftp"] {
            let path = dir.join(format!("{mode}.zst"));
            if path.try_exists()? {
                verify(&std::fs::read(path)?, &transcript)?;
                println!("ZED_DESKTOP_IMPORT_OK {mode} · SharedThread · DbThread · Markdown");
            }
        }
    }
    Ok(())
}

fn verify(data: &[u8], expected: &mobile::Transcript) -> Result<()> {
    let shared = SharedThread::from_bytes(data)?;
    ensure!(shared.version == SharedThread::VERSION && shared.model.is_none());
    ensure!(shared.title.as_ref() == expected.title && shared.messages.len() == 4);
    let db = shared.to_db_thread();
    let markdown = db.to_markdown();
    for (prompt, answer) in &expected.turns {
        ensure!(markdown.contains(prompt) && markdown.contains(answer));
    }
    ensure!(!markdown.contains("hidden-test-only"));
    let projected = mobile::decode(&SharedThread::from_db_thread(&db).to_bytes()?)?;
    ensure!(!projected.omitted && projected.turns == expected.turns);
    Ok(())
}
