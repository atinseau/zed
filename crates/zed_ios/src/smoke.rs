use super::*;
use storage::perform;

fn round_trip(project: &Project, pin: Option<String>) -> Result<()> {
    let run = |path: &str, op: Operation| perform(project, path, &op, pin.clone());
    let dir = format!("test-{}", uuid::Uuid::new_v4());
    run(&dir, Operation::NewFolder)?;
    let path = join(&dir, "été.rs");
    let source = "// édition depuis iOS 🦀\nfn main() {}\n".to_string();
    ensure!(matches!(run(&path, Operation::NewFile)?, Reply::Created));
    ensure!(run(&path, Operation::NewFile).is_err());
    let save = Operation::Save {
        base: String::new(),
        text: source.clone(),
    };
    ensure!(matches!(run(&path, save.clone())?, Reply::Saved));
    ensure!(run(&path, save).is_err());
    ensure!(matches!(run(&path,Operation::Read)?,Reply::Document(t) if t==source));
    let copy = join(&dir, "copie.rs");
    run(&copy, Operation::Copy(source.clone()))?;
    ensure!(matches!(run(&copy,Operation::Read)?,Reply::Document(t) if t==source));
    ensure!(matches!(run(&dir,Operation::List)?,Reply::Entries(v) if v.len()==2));
    ensure!(run("../outside", Operation::Read).is_err());
    Ok(())
}
pub(super) fn check(w: &mut Window, cx: &mut Context<Workspace>) -> Result<()> {
    for (_, name) in view::COMMANDS {
        if !name.is_empty() {
            view::editor_action(name, cx)?;
        }
    }
    eprintln!("ZED_IOS_COMMANDS_OK");
    for ext in [
        "rs", "c", "py", "go", "js", "ts", "tsx", "yaml", "json", "css",
    ] {
        ensure!(languages::load(&format!("code.{ext}"), cx)?.is_some());
    }
    eprintln!("ZED_IOS_LANGUAGES_OK");
    let text = "fn main() {}\n";
    let buf = cx.new(|cx| Buffer::local(text, cx));
    let editor = cx.new(|cx| Editor::for_buffer(buf, None, w, cx));
    editor.update(cx, |ed, cx| {
        let marker = "// iOS 🦀\n";
        ed.replace_text_in_range(None, marker, w, cx);
        let len = marker.encode_utf16().count();
        assert_eq!(ed.text_length_utf16(w, cx), Some(text.len() + len));
        ed.set_selected_text_range(0..len, w, cx);
        assert_eq!(
            ed.selected_text_range(false, w, cx).map(|s| s.range),
            Some(0..len)
        );
        ed.undo(&Undo, w, cx);
        assert_eq!(ed.text(cx), text);
        ed.redo(&Redo, w, cx);
        assert_eq!(ed.text(cx), format!("{marker}{text}"));
    });
    eprintln!("ZED_IOS_EDIT_UNDO_OK");
    let name = format!("Local-{}", uuid::Uuid::new_v4());
    storage::new_project(&name)?;
    ensure!(storage::new_project(&name).is_err());
    ensure!(storage::local_projects()?.contains(&name));
    round_trip(&Project::Local(name.clone()), None)?;
    std::fs::remove_dir_all(storage::projects().join(name))?;
    ensure!(storage::decode(vec![0]).is_err());
    ensure!(storage::decode(vec![1; storage::MAX as usize + 1]).is_err());
    ensure!(Remote::parse("user:pass@host").is_err());
    ensure!(Remote::parse("user@host:2222/src")?.root == "/src");
    eprintln!("ZED_IOS_LOCAL_OK");
    if std::env::var_os("ZED_IOS_SSH_TEST").is_some() {
        let pair = storage::paired().context("missing local pairing")?;
        let project = Project::Server(pair.server);
        ensure!(
            matches!(perform(&project,"",&Operation::List,None)?,Reply::Trust(key) if key==pair.pin)
        );
        let Err(error) = perform(&project, "", &Operation::List, Some("wrong".into())) else {
            anyhow::bail!("Incorrect SSH fingerprint accepted");
        };
        ensure!(
            error.root_cause().to_string() == "Clé du serveur modifiée. Connexion refusée.",
            "Unexpected SSH failure: {error:#}"
        );
        round_trip(&project, Some(pair.pin))?;
        eprintln!("ZED_IOS_SSH_OK");
    }
    Ok(())
}

pub(super) fn market_test(this: &mut Workspace, w: &mut Window, cx: &mut Context<Workspace>) {
    use theme::ActiveTheme;
    let Ok(stage) = std::env::var("ZED_IOS_MARKET_CHECK") else {
        return;
    };
    if stage == "verify" {
        let result = (|| -> Result<()> {
            for id in ["catppuccin", "tokyo-night"] {
                let ext = this
                    .market
                    .installed
                    .get(id)
                    .context("Extension non restaurée")?;
                for name in &ext.variants {
                    theme::ThemeRegistry::global(cx).get(name)?;
                }
                eprintln!(
                    "RESTORED {} {} · {} variants",
                    id,
                    ext.version,
                    ext.variants.len()
                );
            }
            ensure!(
                cx.theme().name.as_ref() == "Tokyo Night",
                "Thème non restauré"
            );
            check_html(this)?;
            eprintln!("ZED_MARKET_RESTART_OK");
            Ok(())
        })();
        if let Err(e) = result {
            eprintln!("MARKET_FAILED {e:#}");
        }
        return;
    }
    if stage == "remove-test" {
        let result = (|| -> Result<()> {
            for id in ["html", "tokyo-night", "catppuccin"] {
                if let Some(ext) = this.market.installed.get(id) {
                    let names = ext.variants.clone();
                    this.remove_extension(id, cx)?;
                    ensure!(
                        names
                            .iter()
                            .all(|n| theme::ThemeRegistry::global(cx).get(n).is_err())
                    );
                    ensure!(
                        !storage::data()
                            .join("extensions")
                            .join(format!("{id}.tgz"))
                            .exists()
                    );
                }
            }
            ensure!(cx.theme().name.as_ref() == "One Dark");
            ensure!(this.market.html.is_none());
            eprintln!("ZED_MARKET_REMOVE_OK");
            Ok(())
        })();
        if let Err(e) = result {
            eprintln!("MARKET_FAILED {e:#}");
        }
        return;
    }
    if stage == "view" {
        this.toggle(Panel::Extensions, w, cx);
        this.market.expanded = Some("tokyo-night".to_owned());
        return;
    }
    let only_html = stage == "html-only";
    if stage != "install" && !only_html {
        return;
    }
    if only_html {
        this.refresh_extensions("html".into(), cx);
    } else {
        this.toggle(Panel::Extensions, w, cx);
    }
    cx.spawn(async move |view, cx| {
        let result = async {
            let mut step = if only_html { 3 } else { 0 };
            for _ in 0..800 {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(125))
                    .await;
                let done = view.update(cx, |this, cx| -> Result<bool> {
                    if this.market.pending {
                        return Ok(false);
                    }
                    ensure!(this.market.status.is_empty(), "{}", this.market.status);
                    match step {
                        0 | 1 => {
                            if step == 0 {
                                eprintln!("ZED_MARKET_CATALOG_OK {}", this.market.items.len());
                            }
                            let id = ["catppuccin", "tokyo-night"][step];
                            let item = this
                                .market
                                .items
                                .iter()
                                .find(|i| i.id.as_ref() == id)
                                .context("Extension absente du catalogue")?
                                .clone();
                            ensure!(market::supported(&item));
                            if !this.market.installed.contains_key(id) {
                                this.install_extension(item, cx);
                            }
                        }
                        2 => {
                            for (id, name) in [
                                ("catppuccin", "Catppuccin Mocha"),
                                ("tokyo-night", "Tokyo Night"),
                            ] {
                                let ext = this
                                    .market
                                    .installed
                                    .get(id)
                                    .context("Extension manquante")?;
                                eprintln!(
                                    "INSTALLED {} {} · {} variants",
                                    id,
                                    ext.version,
                                    ext.variants.len()
                                );
                                this.choose_theme(name, cx)?;
                                ensure!(cx.theme().name.as_ref() == name);
                                eprintln!("ACTIVE {name}");
                            }
                            this.refresh_extensions("html".into(), cx);
                        }
                        3 => {
                            let html = this
                                .market
                                .items
                                .iter()
                                .find(|i| i.id.as_ref() == "html")
                                .context("HTML absent")?
                                .clone();
                            ensure!(market::supported(&html));
                            if !this.market.installed.contains_key("html") {
                                this.install_extension(html, cx);
                            }
                        }
                        _ => {
                            check_html(this)?;
                            eprintln!("ZED_MARKET_INSTALL_OK");
                            return Ok(true);
                        }
                    }
                    step += 1;
                    Ok(false)
                })??;
                if done {
                    return Ok::<_, anyhow::Error>(());
                }
            }
            anyhow::bail!("Délai dépassé")
        }
        .await;
        if let Err(e) = result {
            eprintln!("MARKET_FAILED {e:#}");
        }
    })
    .detach();
}

fn check_html(this: &Workspace) -> Result<()> {
    let support = this.market.html.as_ref().context("HTML inactif")?;
    ensure!(support.formatter);
    eprintln!("HTML_WASM_OK init-extension · language-server-command · provideFormatter");
    let text = "<!-- 🦀 -->\n<di";
    let items = html::request("complete", text, text.encode_utf16().count())?.items;
    ensure!(
        items
            .iter()
            .any(|i| i.label == "div" && i.start == text.encode_utf16().count() - 2)
    );
    let attrs = html::request("complete", "<img sr", 7)?.items;
    ensure!(attrs.iter().any(|i| i.label == "src"));
    ensure!(
        html::request("complete", "<section>", 9)?
            .items
            .iter()
            .any(|i| i.label == "</section>")
    );
    let formatted = html::request("format", "<html><body><p>Hi</p></body></html>", 0)?
        .formatted
        .context("format")?;
    ensure!(formatted.contains('\n') && formatted.contains("<p>Hi</p>"));
    let issues = html::request("check", r#"<div id="a" id="b"><p>Hi</p>"#, 0)?.items;
    ensure!(
        issues
            .iter()
            .any(|i| i.label.contains("duplicate-attribute"))
    );
    ensure!(issues.iter().any(|i| i.label.contains("non fermée")));
    ensure!(
        html::request("check", "<section><p>Hi</p></section>", 0)?
            .items
            .is_empty()
    );
    eprintln!("HTML_SERVICE_OK tags · attributes · closing · UTF-16 · formatting · diagnostics");
    Ok(())
}
