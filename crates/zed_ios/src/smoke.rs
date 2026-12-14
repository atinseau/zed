use super::*;
use storage::perform;

pub(super) fn sync_fixture() -> Result<Option<String>> {
    let Ok(url) = std::env::var("ZED_DUO_TEST_GIT") else {
        return Ok(None);
    };
    let parsed = url::Url::parse(&url)?;
    ensure!(
        parsed.scheme() == "https"
            && parsed.host_str() == Some("127.0.0.1")
            && parsed.path() == "/"
            && parsed.port().is_some(),
        "Invalid fixture"
    );
    Ok(Some(url))
}

fn check_git(project: &Project, pin: Option<String>) -> Result<()> {
    use crate::source_control::{Command::*, Request};
    let run = |command, revision: &str| {
        storage::git(
            project,
            Request {
                command,
                revision: revision.to_owned(),
            },
        )
    };
    ensure!(!run(Status, "")?.initialized);
    let initial = run(Init, "")?;
    ensure!(initial.branch == "main");
    let path = initial
        .files
        .iter()
        .find(|f| f.path.ends_with("/été.rs"))
        .context("Git fixture absent")?
        .path
        .clone();
    let preview = run(
        Diff {
            path: path.clone(),
            staged: false,
        },
        &initial.revision,
    )?;
    ensure!(
        preview
            .diff
            .as_deref()
            .is_some_and(|text| text.contains("édition depuis iOS"))
    );
    ensure!(run(Stage("../outside".into()), &initial.revision).is_err());
    let staged = run(Stage(path.clone()), &initial.revision)?;
    ensure!(staged.files.iter().filter(|file| file.staged).count() == 1);
    ensure!(run(Commit("stale".into()), &initial.revision).is_err());
    let unstaged = run(Unstage(path.clone()), &staged.revision)?;
    ensure!(!unstaged.files.iter().any(|file| file.staged));
    let staged = run(Stage(path.clone()), &unstaged.revision)?;
    let saved = run(Commit("Premier commit".into()), &staged.revision)?;
    ensure!(!saved.files.iter().any(|file| file.path == path));
    ensure!(
        saved
            .history
            .first()
            .is_some_and(|message| message.ends_with("Premier commit"))
    );
    let branch = run(Branch("duo/test".into()), &saved.revision)?;
    ensure!(branch.branch == "duo/test");
    let Reply::Document(base, parent, _) = perform(project, &path, &Operation::Read, pin.clone())?
    else {
        anyhow::bail!("Git fixture read")
    };
    let text = base
        .replace("édition depuis iOS", "premier bloc")
        .replace("fn main()", "fn run()");
    ensure!(matches!(
        perform(
            project,
            &path,
            &Operation::Save {
                base,
                parent,
                text: text.clone()
            },
            pin.clone()
        )?,
        Reply::Saved
    ));
    let status = run(Status, "")?;
    let preview = run(
        Diff {
            path: path.clone(),
            staged: false,
        },
        &status.revision,
    )?;
    let blocks = &preview
        .review
        .as_ref()
        .context("Missing block preview")?
        .blocks;
    ensure!(blocks.len() == 2);
    let add = Hunk {
        path: path.clone(),
        staged: false,
        token: blocks[1].token.clone(),
    };
    let partial = run(add.clone(), &preview.revision)?;
    ensure!(
        partial
            .files
            .iter()
            .filter(|file| file.path == path)
            .count()
            == 2
    );
    ensure!(
        partial
            .diff
            .as_ref()
            .is_some_and(|text| text.contains("premier bloc") && !text.contains("fn run"))
    );
    ensure!(run(add, &preview.revision).is_err());
    let indexed = run(
        Diff {
            path: path.clone(),
            staged: true,
        },
        &partial.revision,
    )?;
    ensure!(
        indexed
            .diff
            .as_ref()
            .is_some_and(|text| text.contains("fn run") && !text.contains("premier bloc"))
    );
    view::git_documents::check_read(project, pin.clone(), &path, &text)?;
    let query = source_control::history::Query {
        path: Some(path.clone()),
        ..Default::default()
    };
    let log = run(History(query.clone()), &indexed.revision)?
        .log
        .context("Log absent")?;
    ensure!(log.entries.len() == 1 && log.entries[0].subject == "Premier commit");
    let blame = run(Blame(path.clone()), "")?
        .attribution
        .context("Git blame")?;
    ensure!(blame.path == path && blame.head == log.entries[0].id);
    let spans = blame.map(&text)?;
    ensure!(
        spans.len() == 1
            && spans[0].start == 1
            && spans[0].end == 13
            && blame.commits[spans[0].commit].sha == log.entries[0].id,
        "Attribution {spans:?}"
    );
    let from_row = run(BlameCommit(log.entries[0].id.clone()), "")?
        .log
        .context("Missing blame commit")?;
    ensure!(from_row.detail.context("Missing detail")?.files[0].path == path);
    ensure!(run(Blame(".git/config".into()), "").is_err());
    eprintln!(
        "ZED_IOS_BLAME_OK {} · UTF-8 · changed rows · HEAD · commit",
        if matches!(project, Project::Server(_)) {
            "SSH"
        } else {
            "local"
        }
    );
    let selection = source_control::history::Query {
        selected: Some(log.entries[0].id.clone()),
        file: Some(path.clone()),
        ..query
    };
    let history = run(History(selection.clone()), &indexed.revision)?;
    let detail = history.log.context("Log")?.detail.context("Commit")?;
    let patch = detail.patch.context("Patch")?;
    ensure!(detail.files.len() == 1 && detail.files[0].path == path);
    ensure!(
        patch.contains("édition depuis iOS")
            && patch.contains("fn main")
            && !patch.contains("fn run")
            && !patch.contains("premier bloc")
    );
    ensure!(run(History(selection.clone()), &preview.revision).is_err());
    ensure!(
        run(
            History(source_control::history::Query {
                selected: Some("0".repeat(40)),
                ..selection
            }),
            &indexed.revision
        )
        .is_err()
    );
    ensure!(run(Status, "")?.revision == indexed.revision);
    eprintln!(
        "ZED_IOS_GIT_HISTORY_OK {} · UTF-8 · initial · stale · unknown · staged unchanged",
        if matches!(project, Project::Server(_)) {
            "SSH"
        } else {
            "local"
        }
    );
    let first = indexed
        .review
        .context("Missing staged preview")?
        .blocks
        .into_iter()
        .next()
        .context("Missing staged block")?;
    let undone = run(
        Hunk {
            path: path.clone(),
            staged: true,
            token: first.token,
        },
        &indexed.revision,
    )?;
    ensure!(!undone.files.iter().any(|file| file.staged));
    ensure!(
        matches!(perform(project,&path,&Operation::Read,pin.clone())?,Reply::Document(work,..) if work == text)
    );
    eprintln!(
        "ZED_IOS_GIT_BLOCKS_OK {}",
        if matches!(project, Project::Server(_)) {
            "SSH"
        } else {
            "local"
        }
    );
    let all = run(StageAll, &undone.revision)?;
    ensure!(!all.files.is_empty() && all.files.iter().all(|f| f.staged));
    ensure!(run(UnstageAll, &undone.revision).is_err());
    let restored = run(UnstageAll, &all.revision)?;
    ensure!(restored.revision == undone.revision && !restored.files.iter().any(|f| f.staged));
    ensure!(
        matches!(perform(project,&path,&Operation::Read,pin.clone())?,Reply::Document(work,..) if work == text)
    );
    eprintln!(
        "ZED_IOS_GIT_INDEX_OK {} · all · stale · reset · unchanged",
        if matches!(project, Project::Server(_)) {
            "SSH"
        } else {
            "local"
        }
    );
    let staged = run(Stage(path.clone()), &restored.revision)?;
    let saved = run(Commit("Version Duo".into()), &staged.revision)?;
    let refs = run(Branches(Default::default()), "")?
        .picker
        .context("Branch list")?
        .entries;
    let tip = |name: &str| {
        refs.iter()
            .find(|r| r.name == name && !r.remote)
            .unwrap()
            .tip
            .clone()
    };
    let target = tip("duo/test");
    let renamed = run(
        RenameBranch {
            name: "duo/test".into(),
            new_name: "duo/review".into(),
            tip: target.clone(),
        },
        &saved.revision,
    )?;
    ensure!(renamed.branch == "duo/review");
    let switch = |dirty| Switch {
        name: "main".into(),
        tip: tip("main"),
        dirty,
    };
    ensure!(run(switch(vec![path.clone()]), &renamed.revision).is_err());
    let main = run(switch(vec![]), &renamed.revision)?;
    ensure!(main.branch == "main" && main.switched_paths.contains(&path));
    ensure!(
        matches!(perform(project,&path,&Operation::Read,pin.clone())?,Reply::Document(work,..) if work.contains("édition depuis iOS") && !work.contains("premier bloc"))
    );
    let new = run(
        Switch {
            name: "duo/review".into(),
            tip: target,
            dirty: vec![],
        },
        &main.revision,
    )?;
    ensure!(
        new.branch == "duo/review"
            && matches!(perform(project,&path,&Operation::Read,pin)?,Reply::Document(work,..) if work==text)
    );
    eprintln!(
        "ZED_IOS_BRANCH_OK {} · list · rename · draft · switch · UTF-8 · return",
        if matches!(project, Project::Server(_)) {
            "SSH"
        } else {
            "local"
        }
    );
    if let Some(base) = sync_fixture()? {
        let local = matches!(project, Project::Local(_));
        let url = format!("{base}/{}.git", if local { "local" } else { "ssh" });
        let mut report = run(
            AddRemote {
                name: "origin".into(),
                url,
            },
            &new.revision,
        )?;
        for mode in [SyncMode::Push, SyncMode::Fetch, SyncMode::Pull] {
            let destination = report.sync.as_ref().context("no sync")?.remotes[0].clone();
            report = run(
                Transfer(source_control::sync::Transfer {
                    mode,
                    destination,
                    dirty: vec![],
                    auth: "duo:fixture".into(),
                }),
                &report.revision,
            )?;
            let info = &report.sync.as_ref().context("no sync result")?.remotes[0];
            ensure!(info.ahead == Some(0) && info.behind == Some(0) && info.target == "duo/review");
        }
        eprintln!(
            "ZED_IOS_SYNC_OK {} · HTTPS · authenticated push · fetch · pull",
            if local { "local" } else { "SSH" }
        );
    }
    ensure!(run(Init, "").is_err());
    ensure!(perform(project, ".git/config", &Operation::Read, None).is_err());
    Ok(())
}

fn round_trip(project: &Project, pin: Option<String>) -> Result<()> {
    let run = |path: &str, operation: Operation| perform(project, path, &operation, pin.clone());
    let directory = format!("test-{}", uuid::Uuid::new_v4());
    run(&directory, Operation::NewFolder)?;
    let path = join(&directory, "été.rs");
    let source = format!(
        "// édition depuis iOS 🦀\n{}fn main() {{}}\n",
        "// code\n".repeat(12)
    );
    let Reply::Created(parent) = run(&path, Operation::NewFile)? else {
        anyhow::bail!("missing file creation")
    };
    ensure!(run(&path, Operation::NewFile).is_err());
    let save = Operation::Save {
        parent: parent.clone(),
        base: String::new(),
        text: source.clone(),
    };
    ensure!(matches!(run(&path, save.clone())?, Reply::Saved));
    ensure!(run(&path, save).is_err());
    ensure!(
        matches!(run(&path, Operation::Read)?, Reply::Document(text, opened, false) if text == source && opened == parent)
    );
    {
        use crate::agent_tools::Query;
        let list = Query::List {
            path: directory.clone(),
        };
        let read = Query::Read {
            path: path.clone(),
            start: 1,
            end: 1,
        };
        ensure!(agent_access::read(project, &list, pin.clone(), None)?.0 == "été.rs\n");
        ensure!(
            agent_access::read(project, &read, pin.clone(), None)?.0
                == "     1\t// édition depuis iOS 🦀\n"
        );
        if matches!(project, Project::Server(_)) {
            ensure!(agent_access::read(project, &read, Some("wrong".to_owned()), None).is_err());
            use crate::agent_search::Search;
            let file_pattern = format!("{directory}/**/*.rs");
            let search = Search::parse(
                "find_path",
                &serde_json::json!({"glob":file_pattern}).to_string(),
            )?;
            let plan = search.plan(project.name(), Default::default(), Default::default())?;
            let Reply::Matches(paths) = run("", Operation::Search(std::sync::Arc::new(plan)))?
            else {
                anyhow::bail!("SSH file lookup")
            };
            ensure!(paths.paths == vec![path.clone()]);
            let search = Search::parse(
                "grep",
                &serde_json::json!({"regex":"ÉDITION","include_pattern":file_pattern}).to_string(),
            )?;
            let plan = search.plan(project.name(), Default::default(), Default::default())?;
            let Reply::Matches(text) = run("", Operation::Search(std::sync::Arc::new(plan)))?
            else {
                anyhow::bail!("SSH grep")
            };
            ensure!(text.hits.len() == 1 && text.hits[0].line == 1 && text.sources[0].1 == source);
            let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
            let plan = search.plan(project.name(), Default::default(), stop)?;
            ensure!(run("", Operation::Search(std::sync::Arc::new(plan))).is_err());
            eprintln!("ZED_IOS_AGENT_SEARCH_SSH_OK find_path · grep · UTF-8 · cancelled");
            eprintln!(
                "ZED_IOS_TOOLS_SSH_OK list_directory · read_file · UTF-8 · wrong pin refused"
            );
        }
    }
    let copy = join(&directory, "copie.rs");
    ensure!(
        matches!(run(&copy, Operation::Copy(source.clone()))?, Reply::Created(created) if created == parent)
    );
    ensure!(
        matches!(run(&copy, Operation::Read)?, Reply::Document(text, opened, false) if text == source && opened == parent)
    );
    ensure!(
        matches!(run(&directory, Operation::List)?, Reply::Entries(entries) if entries.len() == 2)
    );
    let query = crate::project_search::Query {
        text: r"fn\s+main".into(),
        regex: true,
        word: true,
        filters: format!("{directory}/*.rs"),
        ..Default::default()
    };
    let plan = query.compile(Default::default())?;
    let Reply::Matches(report) = run("", Operation::Search(std::sync::Arc::new(plan)))? else {
        anyhow::bail!("Recherche indisponible")
    };
    ensure!(
        report.hits.len() == 2 && report.scanned == 2 && report.skipped == 0,
        "Search count {} scanned {} skipped {}",
        report.hits.len(),
        report.scanned,
        report.skipped
    );
    for hit in report.hits {
        ensure!(
            (hit.path == path || hit.path == copy)
                && hit.line == 14
                && &source[hit.range] == "fn main"
        );
    }
    eprintln!(
        "ZED_IOS_PROJECT_SEARCH_OK {}",
        if pin.is_some() { "SSH" } else { "local" }
    );
    ensure!(run("../outside", Operation::Read).is_err());
    Ok(())
}

fn with_local_project(name: &str, check: impl FnOnce() -> Result<()>) -> Result<()> {
    storage::new_project(name)?;
    let result = check();
    std::fs::remove_dir_all(storage::projects().join(name))?;
    result
}

pub(super) fn check(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Result<()> {
    let mut actions = gpui::generate_list_of_all_registered_actions()
        .map(|action| action.name)
        .collect::<Vec<_>>();
    actions.sort_unstable();
    actions.dedup();
    storage::atomic(
        &storage::data().join("qa-actions.json"),
        &serde_json::to_vec(&actions)?,
    )?;
    eprintln!("ZED_IOS_REGISTRY_OK {}", actions.len());
    for (_, name) in view::COMMANDS {
        if !name.is_empty() {
            view::editor_action(name, cx)?;
        }
    }
    eprintln!("ZED_IOS_COMMANDS_OK");
    for extension in [
        "rs", "c", "py", "go", "js", "ts", "tsx", "yaml", "json", "css",
    ] {
        ensure!(languages::load(&format!("code.{extension}"), cx)?.is_some());
    }
    eprintln!("ZED_IOS_LANGUAGES_OK");
    let text = "fn main() {}\n";
    let buffer = cx.new(|cx| Buffer::local(text, cx));
    let editor = cx.new(|cx| Editor::for_buffer(buffer, None, window, cx));
    editor.update(cx, |editor, cx| {
        let marker = "// iOS 🦀\n";
        editor.replace_text_in_range(None, marker, window, cx);
        let marker_length = marker.encode_utf16().count();
        assert_eq!(
            editor.text_length_utf16(window, cx),
            Some(text.len() + marker_length)
        );
        editor.set_selected_text_range(0..marker_length, window, cx);
        assert_eq!(
            editor
                .selected_text_range(false, window, cx)
                .map(|selection| selection.range),
            Some(0..marker_length)
        );
        editor.undo(&Undo, window, cx);
        assert_eq!(editor.text(cx), text);
        editor.redo(&Redo, window, cx);
        assert_eq!(editor.text(cx), format!("{marker}{text}"));
    });
    eprintln!("ZED_IOS_EDIT_UNDO_OK");
    market::check_fixtures(cx)?;
    language_tools::check_edits(window, cx)?;
    agent::check(workspace, window, cx)?;
    let name = format!("Local-{}", uuid::Uuid::new_v4());
    let failure = with_local_project(&name, || anyhow::bail!("forced fixture failure"));
    ensure!(failure.is_err_and(|error| error.to_string() == "forced fixture failure"));
    ensure!(!storage::projects().join(&name).try_exists()?);
    with_local_project(&name, || {
        ensure!(storage::new_project(&name).is_err());
        ensure!(storage::local_projects()?.contains(&name));
        let path = storage::projects().join(&name).join("locked.txt");
        std::fs::write(&path, "original")?;
        std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o444))?;
        let mut session = Session::read(name.clone(), "locked.txt".into(), Vec::new())?;
        let (path, text) = session
            .documents
            .pop_front()
            .context("missing read-only tab")?;
        let tab = workspace.create_document(path, text, Some(&session.project), window, cx);
        ensure!(tab.editor.read(cx).read_only(cx));
        tab.editor.update(cx, |editor, cx| {
            editor.replace_text_in_range(None, "edit", window, cx);
        });
        ensure!(tab.contents(false, cx).is_err());
        ensure!(tab.converted_contents(language::LineEnding::Windows, cx).is_err());
        ensure!(tab.contents(true, cx)? == "original");
        let project = Project::local(name.clone());
        round_trip(&project, None)?;
        check_git(&project, None)?;
        eprintln!("ZED_IOS_GIT_LOCAL_OK");
        Ok(())
    })?;
    ensure!(storage::decode(vec![0]).is_err());
    ensure!(storage::decode(vec![1; storage::MAX as usize + 1]).is_err());
    ensure!(Remote::parse("user:pass@host").is_err());
    ensure!(Remote::parse("user@host:2222/src")?.root == "/src");
    storage::check_regressions()?;
    eprintln!("ZED_IOS_LOCAL_OK");
    if std::env::var_os("ZED_IOS_SSH_TEST").is_some() {
        let pair = storage::paired().context("missing local pairing")?;
        let project = Project::Server(Remote::parse(&format!(
            "duo@127.0.0.1:{}/",
            pair.server.port
        ))?);
        ensure!(
            matches!(perform(&project, "", &Operation::List, None)?, Reply::Trust(key) if key == pair.pin)
        );
        let Err(error) = perform(&project, "", &Operation::List, Some("wrong".into())) else {
            anyhow::bail!("Incorrect SSH fingerprint accepted");
        };
        ensure!(
            error.root_cause().to_string() == "Clé du serveur modifiée. Connexion refusée.",
            "Unexpected SSH failure: {error:#}"
        );
        let paired = Project::Server(pair.server);
        let Err(error) = perform(&paired, "", &Operation::List, None) else {
            anyhow::bail!("Mac pairing accepted without a fingerprint");
        };
        ensure!(
            error.root_cause().to_string()
                == "Clé du serveur modifiée. Connexion refusée. Réessayez.",
            "Unexpected pairing failure: {error:#}"
        );
        round_trip(&paired, Some(pair.pin.clone()))?;
        // The paired identity survives port rotation, but must never merge with
        // a manually configured login, even to the same SFTP root.
        let mut settings = Settings::default();
        ensure!(matches!(
            perform(&project, "", &Operation::List, Some(pair.pin.clone()))?,
            Reply::Entries(_)
        ));
        let Project::Server(ref manual) = project else {
            unreachable!()
        };
        ensure!(project.agent_scope(&settings).is_err());
        settings.pins.insert(manual.endpoint(), pair.pin.clone());
        let ordinary = project.agent_scope(&settings)?;
        let key = paired.agent_scope(&settings)?;
        ensure!(key != ordinary && paired.clone().for_open().agent_scope(&settings)? == key);
        let mut record = crate::thread_store::Record::default();
        record.push("duo.rs", "SSH 🦀".into(), "Réponse".into());
        let path = thread_history::database();
        let db = crate::thread_store::Store::open(&path, key)?;
        db.save(&record)?;
        ensure!(
            crate::thread_store::Store::open(&path, ordinary)?
                .get(&record.id)
                .is_err()
        );
        let saved = db.get(&record.id)?;
        ensure!(saved.context() == record.context());
        db.remove(&saved)?;
        eprintln!("ZED_IOS_THREAD_SSH_OK paired · SFTP · trusted host · separate histories");
        check_git(&paired, Some(pair.pin))?;
        eprintln!("ZED_IOS_GIT_MAC_OK");
        eprintln!("ZED_IOS_SSH_OK");
    }
    Ok(())
}

#[path="market_update_smoke.rs"]
pub(super) mod market_update_smoke;
#[path="toml_smoke.rs"]
mod toml_smoke;

pub(super) fn market_test(window: &mut Window, cx: &mut Context<Workspace>) {
    let Ok(stage) = std::env::var("ZED_IOS_MARKET_CHECK") else {
        return;
    };
    cx.spawn_in(window, async move |view, cx| {
        if let Err(error) = run_market_test(&stage, &view, cx).await {
            eprintln!("MARKET_FAILED {error:#}");
        }
    })
    .detach();
}

async fn wait_for_market(
    view: &gpui::WeakEntity<Workspace>,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    for _ in 0..800 {
        let ready = view.read_with(cx, |workspace, _| -> Result<bool> {
            if workspace.busy || workspace.market.pending {
                return Ok(false);
            }
            ensure!(
                workspace.market.status.is_empty(),
                "{}",
                workspace.market.status
            );
            Ok(true)
        })??;
        if ready {
            return Ok(());
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(125))
            .await;
    }
    anyhow::bail!("Délai dépassé")
}

async fn install(
    view: &gpui::WeakEntity<Workspace>,
    id: &str,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    view.update(cx, |workspace, cx| -> Result<()> {
        let item = workspace
            .market
            .items
            .iter()
            .find(|item| item.id.as_ref() == id)
            .with_context(|| format!("{id} absent du catalogue"))?
            .clone();
        ensure!(market::supported(&item));
        match workspace.market.installed.get(id) {
            None => workspace.install_extension(item, cx),
            Some(package) if !package.enabled => workspace.toggle_snippet_pack(id, cx)?,
            _ => {}
        }
        Ok(())
    })??;
    wait_for_market(view, cx).await?;
    view.read_with(cx, |workspace, _| {
        let extension = workspace
            .market
            .installed
            .get(id)
            .context("Extension manquante")?;
        eprintln!(
            "INSTALLED {} {} · {} variants · {} snippets",
            id,
            extension.version,
            extension.variants.len(),
            extension.snippets.values().map(Vec::len).sum::<usize>()
        );
        Ok(())
    })?
}

async fn run_market_test(
    stage: &str,
    view: &gpui::WeakEntity<Workspace>,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    use theme::ActiveTheme;
    wait_for_market(view, cx).await?;
    if let Some(phase)=stage.strip_prefix("toml-"){
        return toml_smoke::run(phase,view,cx).await;
    }
    if let Some(phase)=stage.strip_prefix("upgrade-"){
        return market_update_smoke::run(phase,view,cx).await;
    }
    match stage {
        "verify" => {
            view.read_with(cx, |workspace, cx| {
                for id in ["catppuccin", "tokyo-night"] {
                    let extension = workspace
                        .market
                        .installed
                        .get(id)
                        .context("Extension non restaurée")?;
                    for name in &extension.variants {
                        theme::ThemeRegistry::global(cx).get(name)?;
                    }
                    eprintln!(
                        "RESTORED {} {} · {} variants",
                        id,
                        extension.version,
                        extension.variants.len()
                    );
                }
                ensure!(
                    cx.theme().name.as_ref() == "Tokyo Night",
                    "Thème non restauré"
                );
                check_html(workspace)
            })??;
            verify_snippet_extensions(view, cx).await?;
            eprintln!("ZED_MARKET_RESTART_OK");
        }
        "disable-test" | "enable-test" => {
            let enable = stage == "enable-test";
            view.update(cx, |w, cx| -> Result<()> {
                ensure!(
                    w.market
                        .installed
                        .get("python-snippets")
                        .context("Python absent")?
                        .enabled
                        != enable
                );
                ensure!(w.snippets.entries("python").is_empty() == enable);
                w.toggle_snippet_pack("python-snippets", cx)
            })??;
            wait_for_market(view, cx).await?;
            view.read_with(cx, |w, _| -> Result<()> {
                ensure!(w.market.installed["python-snippets"].enabled == enable);
                ensure!(w.snippets.entries("python").is_empty() != enable);
                ensure!(!w.snippets.entries("rust").is_empty());
                Ok(())
            })??;
            if enable {
                verify_snippet_extensions(view, cx).await?;
                eprintln!("ZED_MARKET_ENABLE_OK");
            } else {
                eprintln!("ZED_MARKET_DISABLE_OK");
            }
        }
        "remove-test" => {
            view.update(cx, |w, cx| w.toggle_snippet_pack("rust-snippets", cx))??;
            wait_for_market(view, cx).await?;
            for id in [
                "python-snippets",
                "typescript-snippets",
                "rust-snippets",
                "html",
                "tokyo-night",
                "catppuccin",
            ] {
                let names = view.update(cx, |workspace, cx| -> Result<_> {
                    let names = workspace
                        .market
                        .installed
                        .get(id)
                        .context("Extension absente")?
                        .variants
                        .clone();
                    workspace.remove_extension(id, cx)?;
                    Ok(names)
                })??;
                wait_for_market(view, cx).await?;
                view.read_with(cx, |workspace, cx| -> Result<()> {
                    ensure!(!workspace.market.installed.contains_key(id));
                    ensure!(
                        !storage::data()
                            .join("extensions")
                            .join(format!("{id}.inactive"))
                            .try_exists()?
                    );
                    if let Some(scope) = id.strip_suffix("-snippets") {
                        ensure!(
                            workspace.snippets.entries(scope).is_empty(),
                            "Retained {scope}"
                        );
                    }
                    ensure!(
                        names
                            .iter()
                            .all(|name| theme::ThemeRegistry::global(cx).get(name).is_err())
                    );
                    ensure!(
                        !storage::data()
                            .join("extensions")
                            .join(format!("{id}.tgz"))
                            .try_exists()?
                    );
                    Ok(())
                })??;
            }
            view.read_with(cx, |workspace, cx| -> Result<()> {
                ensure!(cx.theme().name.as_ref() == "One Dark");
                ensure!(workspace.market.html.is_none());
                Ok(())
            })??;
            eprintln!("ZED_MARKET_REMOVE_OK");
        }
        "install" | "html-only" => {
            if stage == "install" {
                view.update_in(cx, |workspace, window, cx| {
                    workspace.open_document("exemple.py".into(), String::new(), window, cx);
                    workspace.toggle(Panel::Extensions, window, cx)
                })?;
                wait_for_market(view, cx).await?;
                let count = view.read_with(cx, |workspace, _| workspace.market.items.len())?;
                eprintln!("ZED_MARKET_CATALOG_OK {count}");
                if view.read_with(cx, |w, _| w.market.installed.is_empty())? {
                    touch_install_snippets(view, cx).await?;
                }
                for id in ["catppuccin", "tokyo-night"] {
                    install(view, id, cx).await?;
                }
                for id in ["python-snippets", "rust-snippets", "typescript-snippets"] {
                    install(view, id, cx).await?;
                }
                for name in ["Catppuccin Mocha", "Tokyo Night"] {
                    view.update(cx, |workspace, cx| workspace.choose_theme(name, cx))??;
                    wait_for_market(view, cx).await?;
                    ensure!(view.read_with(cx, |_, cx| cx.theme().name.as_ref() == name)?);
                    eprintln!("ACTIVE {name}");
                }
            }
            view.update(cx, |workspace, cx| {
                workspace.refresh_extensions("html".into(), cx)
            })?;
            wait_for_market(view, cx).await?;
            install(view, "html", cx).await?;
            view.read_with(cx, |workspace, _| check_html(workspace))??;
            let test = view.update_in(cx, |workspace, window, cx| {
                workspace.check_html_workspace(window, cx)
            })?;
            test.await?;
            if stage == "install" {
                verify_snippet_extensions(view, cx).await?;
            }
            eprintln!("ZED_MARKET_INSTALL_OK");
        }
        "view" => view.update_in(cx, |workspace, window, cx| {
            workspace.toggle(Panel::Extensions, window, cx);
            workspace.market.expanded = Some("tokyo-night".to_owned());
        })?,
        _ => anyhow::bail!("Étape inconnue"),
    }
    Ok(())
}

fn check_html(this: &Workspace) -> Result<()> {
    let support = this.market.html.as_ref().context("HTML inactif")?;
    ensure!(support.formatter);
    eprintln!("HTML_WASM_OK init-extension · language-server-command · provideFormatter");
    let text = "<!-- 🦀 -->\n<di";
    let items = language_tools::request("complete", text, text.encode_utf16().count())?.items;
    ensure!(
        items
            .iter()
            .any(|item| item.label == "div" && item.start == text.encode_utf16().count() - 2)
    );
    let attributes = language_tools::request("complete", "<img sr", 7)?.items;
    ensure!(attributes.iter().any(|item| item.label == "src"));
    ensure!(
        language_tools::request("complete", "<section>", 9)?
            .items
            .iter()
            .any(|item| item.label == "</section>")
    );
    let formatted = language_tools::request("format", "<html><body><p>Hi</p></body></html>", 0)?
        .formatted
        .context("format")?;
    ensure!(formatted.contains('\n') && formatted.contains("<p>Hi</p>"));
    let issues = language_tools::request("check", r#"<div id="a" id="b"><p>Hi</p>"#, 0)?.items;
    ensure!(
        issues
            .iter()
            .any(|item| item.code.as_deref() == Some("duplicate-attribute"))
    );
    ensure!(issues.iter().any(|item| item.label.contains("non fermée")));
    ensure!(
        language_tools::request("check", "<section><p>Hi</p></section>", 0)?
            .items
            .is_empty()
    );
    eprintln!("HTML_SERVICE_OK tags · attributes · closing · UTF-16 · formatting · diagnostics");
    Ok(())
}

async fn verify_snippet_extensions(
    view: &gpui::WeakEntity<Workspace>,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    let (editor, commands) = view.update_in(cx, |w, window, cx| -> Result<_> {
        for (scope, prefix) in [
            ("python", "ifm"),
            ("rust", "let-vec"),
            ("typescript", "log"),
        ] {
            let entries = w.snippets.entries(scope);
            ensure!(
                entries
                    .iter()
                    .any(|entry| entry.prefix.iter().any(|p| p == prefix)),
                "Missing {scope} {prefix}"
            );
            ensure!(
                w.market.installed[&format!("{scope}-snippets")].snippets[scope].len()
                    == entries.len()
            );
        }
        ensure!(
            w.snippets.entries("plaintext").is_empty(),
            "Language scope leak"
        );
        if w.tabs.is_empty() {
            w.open_document("exemple.py".into(), String::new(), window, cx);
        }
        ensure!(w.tabs.len() == 1 && w.tabs[0].path == "exemple.py" && w.project.is_none());
        w.sidebar = false;
        w.compact_panel = false;
        w.focus(window, cx);
        window.request_virtual_keyboard();
        cx.notify();
        Ok((
            w.tabs[0].editor.clone(),
            EditorCommands::for_window(window).context("UIKit")?,
        ))
    })??;
    workspace_smoke::wait_responder(&commands, editor.entity_id(), true, cx).await?;
    view.update_in(cx, |w, window, cx| {
        for key in ["i", "f", "m"] {
            w.edit(key, window, cx);
        }
        editor.update(cx, |e, cx| e.finalize_last_transaction(cx));
    })?;
    workspace_smoke::completion_menu(view, &editor, "ifm", cx).await?;
    commands.send(Command::Confirm)?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let text = editor.read(cx).text(cx);
        ensure!(
            text == "from module import item" && editor.read(cx).in_snippet(),
            "Python insertion {text:?}"
        );
        w.edit("pathlib", window, cx);
        w.edit("⇥", window, cx);
        w.edit("Path", window, cx);
        let text = editor.read(cx).text(cx);
        ensure!(
            text == "from pathlib import Path",
            "Python tabstops {text:?}"
        );
        w.show_snippets(window, cx);
        let sheet = w.snippet_sheet.as_ref().context("Library")?;
        sheet
            .filter
            .update(cx, |e, cx| e.set_text("import", window, cx));
        Ok(())
    })??;
    if std::env::var_os("ZED_IOS_PACK_CAPTURE").is_some()
        && std::env::var("ZED_IOS_MARKET_CHECK").as_deref() == Ok("enable-test")
    {
        eprintln!("ZED_MARKET_PACK_VISIBLE");
        cx.background_executor()
            .timer(std::time::Duration::from_secs(3))
            .await;
    }
    view.update_in(cx, |w, window, cx| -> Result<()> {
        w.close_snippets(window, cx);
        for (path, query, after) in [
            ("vecteur.rs", "let-vec", "let vec = vec![];"),
            ("console.ts", "Console Log", "console.log()"),
        ] {
            w.open_document(path.into(), String::new(), window, cx);
            w.show_snippets(window, cx);
            let sheet = w.snippet_sheet.as_ref().context("Langage")?;
            let item = w
                .snippets
                .filtered(&sheet.scope, query)
                .into_iter()
                .next()
                .context("Missing template")?;
            w.expand_snippet(&item, window, cx);
            let text = w.tabs[w.active].editor.read(cx).text(cx);
            ensure!(text == after, "Inserted {path} {text:?}");
            w.edit("undo", window, cx);
            ensure!(
                w.tabs[w.active].editor.read(cx).text(cx).is_empty(),
                "Undo {path}"
            );
        }
        w.open_document("notes.txt".into(), String::new(), window, cx);
        w.show_pack("typescript-snippets", "typescript", window, cx);
        let sheet = w.snippet_sheet.as_ref().context("Explicit pack")?;
        ensure!(
            sheet.pack.is_some() && sheet.scope == "plaintext",
            "Scope {}",
            sheet.scope
        );
        let item = sheet
            .choices(&w.snippets, "Console Log")
            .into_iter()
            .next()
            .context("Explicit insertion")?;
        w.expand_snippet(&item, window, cx);
        ensure!(w.tabs[w.active].editor.read(cx).text(cx) == "console.log()");
        w.edit("undo", window, cx);
        ensure!(w.tabs[w.active].editor.read(cx).text(cx).is_empty());
        Ok(())
    })??;
    eprintln!(
        "ZED_MARKET_SNIPPETS_OK Python · Rust · TypeScript · native completion · explicit pack · tabstops · undo"
    );
    Ok(())
}

thread_local! {
    static MARKET_POINT:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
    static MARKET_INSTALL:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
}

pub(super) fn locate_market_control(row: gpui::Div, install: bool) -> gpui::Div {
    row.on_children_prepainted(move |bounds, _, _| {
        if let Some(button) = bounds.last() {
            if install {
                MARKET_INSTALL.set(Some(button.center()));
            } else {
                MARKET_POINT.set(Some(button.center()));
            }
        }
    })
}

async fn touch_install_snippets(
    view: &gpui::WeakEntity<Workspace>,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    for install in [false, true] {
        let control = if install {
            &MARKET_INSTALL
        } else {
            &MARKET_POINT
        };
        control.set(None);
        view.update(cx, |_, cx| cx.notify())?;
        for _ in 0..250 {
            if control.get().is_some() {
                break;
            }
            cx.background_executor()
                .timer(std::time::Duration::from_millis(10))
                .await;
        }
        let point = control.get().context("Bouton de catalogue introuvable")?;
        if install && std::env::var_os("ZED_IOS_PACK_CAPTURE").is_some() {
            eprintln!("ZED_MARKET_FILTER_VISIBLE");
            cx.background_executor()
                .timer(std::time::Duration::from_secs(3))
                .await;
        }
        let (sent, received) = futures::channel::oneshot::channel();
        view.update_in(cx, |_, window, cx| {
            window.on_next_frame(move |window, cx| {
                workspace_smoke::tap(point, window, cx);
                assert!(sent.send(()).is_ok());
            });
            cx.notify();
        })?;
        received.await?;
        wait_for_market(view, cx).await?;
        view.read_with(cx, |w, _| -> Result<()> {
            ensure!(w.market.snippets_only, "Filtre Extraits inactif {point:?}");
            ensure!(
                w.market.installed.contains_key("python-snippets") == install,
                "Installation tactile absente {point:?}"
            );
            Ok(())
        })??;
    }
    eprintln!("ZED_MARKET_TOUCH_OK filter · install · Python");
    Ok(())
}
