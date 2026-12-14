use super::*;

pub(super) fn check(window: &mut Window, cx: &mut App) -> Result<()> {
    for name in ["One Light", "One Dark"] {
        let theme = theme::ThemeRegistry::global(cx).get(name)?;
        let mut field = view::form_field(&theme);
        ensure!(field.style().background == Some(theme.colors().editor_background.into()));
        ensure!(theme.colors().editor_background != theme.colors().editor_foreground);
    }
    let mut row_height = |width| {
        let title = div().flex().child("Thème").child("Installer");
        view::catalogue_row(title, "v12.34.56  ·  12345678 téléchargements".into())
            .w(px(width))
            .into_any_element()
            .layout_as_root(gpui::AvailableSpace::min_size(), window, cx)
            .height
    };
    ensure!(
        row_height(160.) > row_height(270.),
        "Catalogue metadata did not wrap"
    );
    for width in [180., 320., 390., 650., 900.] {
        let mut start = 0;
        while start < 48 {
            let page = view::suggestion_page(width, 48, start, 96.);
            ensure!(page.start == start && !page.is_empty() && page.end <= 48);
            if start > 0 {
                ensure!(view::suggestion_page(width, 48, start - 1, 96.).end == start);
            }
            start = page.end;
        }
    }
    for (path, expected) in [
        ("rs", "Texte"),
        ("src/rs", "Texte"),
        ("src.rs/README", "Texte"),
        (".rs", "Texte"),
        ("test.cjs", "JavaScript"),
        ("nested/test.mts", "TypeScript"),
        ("types.cts", "TypeScript"),
        ("types.pyi", "Python"),
        ("flake.lock", "JSON"),
        ("folder/.clangd", "YAML"),
        ("file.h", "C"),
        ("x.json.dist", "JSON"),
    ] {
        ensure!(languages::name(path) == expected, "language for {path}");
    }
    for ext in [
        "rs", "js", "ts", "tsx", "py", "go", "c", "json", "css", "yaml",
    ] {
        ensure!(languages::load(&format!("fixture.{ext}"), cx)?.is_some());
    }
    let rust = languages::load("first.rs", cx)?.context("Rust")?;
    let other = languages::load("second.rs", cx)?.context("Rust")?;
    ensure!(std::sync::Arc::ptr_eq(&rust, &other));
    let fixture = cx.new(|cx| Workspace::new(window, cx));
    fixture.update(cx, |workspace, cx| check_documents(workspace, window, cx))
}

fn check_documents(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Result<()> {
    for folder in ["production", "staging"] {
        let root = format!("/Users/developer/work/{folder}");
        let mut remote = Remote::parse(&format!("user@example.invalid:2222{root}"))?;
        remote.label = "Build".into();
        let title = view::remote_title(&remote);
        ensure!(title.starts_with(folder));
        let detail = view::remote_detail(&remote);
        ensure!(
            detail
                .lines()
                .eq(["user@[example.invalid]:2222", root.as_str()])
        );
        workspace.project = Some(Project::Server(remote));
        ensure!(workspace.header_title(false, false) == title);
    }
    let mut relative = Remote::parse("user@example.invalid")?;
    relative.root = "work".into();
    ensure!(view::remote_detail(&relative).ends_with("22\nwork"));
    workspace.project = None;
    workspace.profiles.preparing_key = true;
    ensure!(workspace.profiles.require_key_ready().is_err());
    workspace.profiles.preparing_key = false;
    workspace.profiles.require_key_ready()?;
    let missing = (0..12)
        .map(|index| format!("{} {index}.txt", "long ".repeat(36)))
        .collect::<Vec<_>>();
    workspace.message(missing.join(", "), true, cx);
    for expanded in [false, true] {
        workspace.notice_expanded = expanded;
        let height = px(320.);
        let notice = workspace
            .notice_view(height, cx)
            .w(px(320.))
            .into_any_element()
            .layout_as_root(gpui::AvailableSpace::min_size(), window, cx);
        // Leave the header, file controls and at least one full row reachable.
        ensure!(height - notice.height >= px(46. + 43. + 44.));
        ensure!(notice.height >= px(40.));
    }
    workspace.market.pending = true;
    workspace.toggle(Panel::Extensions, window, cx);
    ensure!(workspace.market.shown > 0);
    workspace.refresh_extensions("html".into(), cx);
    for pending in [true, false] {
        workspace.market.pending = pending;
        workspace.toggle(Panel::Files, window, cx);
        workspace.toggle(Panel::Extensions, window, cx);
        ensure!(workspace.market.query == "html" && workspace.market.pending == pending);
    }
    workspace.market = market::Market::default();
    let mut menu_size = |path: &str, limit: f32| {
        workspace.open_document(path.into(), String::new(), window, cx);
        let size = workspace
            .file_menu(false, px(limit), cx)
            .into_any_element()
            .layout_as_root(gpui::AvailableSpace::min_size(), window, cx);
        workspace.close(workspace.active, window, cx);
        size
    };
    // Once both paths reach the scroll limit the outer heights coincide.
    let short = menu_size("index.html", 900.);
    for folder in ["dev", "prod"] {
        let path = format!("a-very-long-shared-directory-name/{folder}/index.html");
        let long = menu_size(&path, 900.);
        let constrained = menu_size(&path, 400.);
        ensure!(
            constrained.width == long.width && constrained.height == long.height.min(px(400.)),
            "File menu exceeds available height"
        );
        ensure!(
            long.width == short.width && long.height > short.height,
            "File menu did not wrap {folder} path"
        );
    }
    ensure!(storage::valid(".zed-notes"));
    for form in [Form::Project, Form::File, Form::Folder, Form::Copy] {
        workspace.present(form, window, cx);
        workspace.input.update(cx, |field, cx| {
            field.replace_text_in_range(None, "main\n.rs", window, cx);
        });
        ensure!(workspace.apply(window, cx).is_err());
        ensure!(!workspace.busy && workspace.input.read(cx).text(cx) == "main\n.rs");
        for name in [
            "\tdraft.txt",
            "draft.txt\t",
            "\u{85}draft.txt",
            "draft.txt\u{b}",
        ] {
            workspace
                .input
                .update(cx, |field, cx| field.set_text(name, window, cx));
            let error = workspace
                .apply(window, cx)
                .err()
                .context("Accepted a control character")?;
            ensure!(error.to_string() == "Nom non valide ou réservé");
            ensure!(
                !workspace.busy
                    && workspace.form.is_some()
                    && workspace.input.read(cx).text(cx) == name
            );
        }
        workspace.dismiss(window, cx);
    }
    for form in [Form::File, Form::Copy, Form::Folder] {
        workspace.present(form, window, cx);
        workspace
            .input
            .update(cx, |field, cx| field.set_text(".DS_Store", window, cx));
        ensure!(workspace.apply(window, cx).is_err() && workspace.form.is_some());
        workspace.dismiss(window, cx);
    }
    workspace.open_document("private/a.txt".into(), String::new(), window, cx);
    workspace.directory = "public".into();
    workspace.toggle(Panel::Files, window, cx);
    workspace.activate(0, window, cx);
    workspace.present(Form::Copy, window, cx);
    ensure!(workspace.copy_destination() == "Dossier · ./public");
    workspace.dismiss(window, cx);
    workspace.directory.clear();
    ensure!(workspace.copy_destination() == "Dossier · ./");
    workspace.close(0, window, cx);
    workspace.open_document("a.txt".into(), "original".into(), window, cx);
    let first = workspace.tabs[0].editor.clone();
    first.update(cx, |editor, cx| editor.set_text("unsaved", window, cx));
    workspace.tabs[0].dirty = true;
    workspace.present(Form::Project, window, cx);
    workspace
        .input
        .update(cx, |input, cx| input.set_text("created", window, cx));
    workspace.busy = true;
    workspace.project_created("created".into(), Ok(()), window, cx);
    ensure!(!workspace.busy && workspace.error && workspace.notice.contains("modifiés"));
    ensure!(workspace.project.is_none() && workspace.tabs[0].editor == first);
    ensure!(workspace.sidebar && workspace.header_title(true, true) == "● a.txt");
    ensure!(workspace.header_title(true, false) == "Zed");
    workspace.present(Form::Find, window, cx);
    ensure!(workspace.header_title(true, false) == "● a.txt");
    ensure!(workspace.header_title(false, false) == "Chercher");
    workspace.dismiss(window, cx);
    // Files may have removed the path even though its editor is still alive.
    for form in [Form::File, Form::Copy, Form::Folder] {
        workspace.present(form, window, cx);
        workspace
            .input
            .update(cx, |input, cx| input.set_text("a.txt", window, cx));
        ensure!(workspace.apply(window, cx).is_err());
        workspace.dismiss(window, cx);
    }
    workspace.open_document("a.txt".into(), "recreated".into(), window, cx);
    ensure!(workspace.tabs.len() == 1 && first.read(cx).text(cx) == "unsaved");
    workspace.open_document("b.txt".into(), String::new(), window, cx);
    workspace.tabs[1].dirty = true;
    workspace.close(1, window, cx);
    workspace.tabs.swap(0, 1);
    workspace.discard(window, cx);
    ensure!(
        workspace.tabs.len() == 1 && workspace.tabs[0].editor == first && workspace.tabs[0].dirty
    );
    overlapping_save(workspace, window, cx)?;
    close_dirty_tab(workspace, window, cx)?;
    line_endings(workspace, window, cx)?;
    unreadable_settings(workspace, window, cx)?;
    failed_profile_write(workspace, window, cx)?;
    filter_actions(workspace, window, cx)?;
    resume_find(workspace, window, cx)?;
    literal_find(workspace, window, cx)?;
    navigate_find(workspace, window, cx)?;
    folded_targets(workspace, window, cx)?;
    full_directory(workspace, window, cx)?;
    workspace.locals = vec!["known".into()];
    workspace.projects_listed(Err(anyhow::anyhow!("inaccessible")), cx);
    workspace.activate(0, window, cx);
    ensure!(
        workspace.locals == ["known"]
            && workspace.error
            && workspace.notice.contains("inaccessible")
    );
    workspace.tabs[0].path = "fallback.rs".into();
    ensure!(workspace.tabs[0].language_name().as_ref() == "Texte");
    Ok(())
}

fn full_directory(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Result<()> {
    workspace.entries = ["a", "src"]
        .into_iter()
        .map(|name| Entry {
            name: name.into(),
            folder: false,
        })
        .collect();
    workspace.created(
        "src".into(),
        Operation::NewFolder,
        DocumentParent::Untracked,
        None,
        window,
        cx,
    );
    ensure!(
        workspace.entries.len() == 2
            && workspace.entries[0].name == "src"
            && workspace.entries[0].folder
    );
    workspace.created(
        "src".into(),
        Operation::NewFile,
        DocumentParent::Untracked,
        None,
        window,
        cx,
    );
    ensure!(
        workspace.entries.len() == 2
            && workspace.entries[1].name == "src"
            && !workspace.entries[1].folder
    );
    ensure!(workspace.tabs[workspace.active].path == "src");
    workspace.close(workspace.active, window, cx);
    workspace.entries = (0..storage::MAX_ENTRIES - 1)
        .map(|index| Entry {
            name: index.to_string(),
            folder: false,
        })
        .collect();
    workspace.created(
        "last".into(),
        Operation::NewFolder,
        DocumentParent::Untracked,
        None,
        window,
        cx,
    );
    for form in [Form::File, Form::Folder, Form::Copy] {
        workspace.present(form.clone(), window, cx);
        workspace
            .input
            .update(cx, |input, cx| input.set_text("rescue", window, cx));
        let result = workspace.apply(window, cx);
        if matches!(form, Form::Copy) {
            result?;
            ensure!(workspace.form.is_none());
        } else {
            ensure!(result.is_err() && workspace.form.is_some());
            workspace.dismiss(window, cx);
        }
    }
    workspace.created(
        "rescue".into(),
        Operation::Copy("draft".into()),
        DocumentParent::Untracked,
        None,
        window,
        cx,
    );
    ensure!(workspace.entries.len() == storage::MAX_ENTRIES);
    ensure!(workspace.tabs[workspace.active].base == "draft");
    ensure!(workspace.error && workspace.notice.contains(&storage::MAX_ENTRIES.to_string()));
    Ok(())
}

fn overlapping_save(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Result<()> {
    let editor = workspace.tabs[0].editor.clone();
    let snapshot = workspace.tabs[0].buffer.read(cx).text_snapshot();
    editor.update(cx, |editor, cx| {
        editor.finalize_last_transaction(cx);
        editor.replace_text_in_range(None, "!", window, cx);
    });
    workspace.busy = true;
    workspace.save(window, cx);
    ensure!(workspace.busy && workspace.error && workspace.notice.contains("Réessayez"));
    workspace.open_document("other.txt".into(), String::new(), window, cx);
    workspace.busy = false;
    workspace.saved(
        PendingSave {
            editor: editor.clone(),
            snapshot,
            close: Some(Default::default()),
        },
        "unsaved".into(),
        window,
        cx,
    );
    ensure!(workspace.tabs[0].dirty && workspace.tabs[0].base == "unsaved");
    ensure!(workspace.error && workspace.notice.contains("a.txt"));
    ensure!(workspace.tabs[1].base.is_empty());
    editor.update(cx, |editor, cx| editor.undo(&Undo, window, cx));
    ensure!(!workspace.tabs[0].buffer.read(cx).is_dirty());
    Ok(())
}

fn close_dirty_tab(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Result<()> {
    for path in ["src/index.html", "test/index.html"] {
        workspace.open_document(path.into(), String::new(), window, cx);
        workspace.tabs[workspace.active].dirty = true;
        workspace.close(workspace.active, window, cx);
        let Some(Form::Close(_, target, _)) = &workspace.form else {
            anyhow::bail!("Missing discard prompt")
        };
        ensure!(view::close_prompt(target) == format!("Fermer {path} ?"));
        workspace.dismiss(window, cx);
    }
    workspace.open_document("draft".into(), "mixed\r\nlines\n".into(), window, cx);
    let index = workspace.active;
    let editor = workspace.tabs[index].editor.clone();
    editor.update(cx, |editor, cx| {
        editor.replace_text_in_range(None, "!", window, cx)
    });
    workspace.tabs[index].dirty = true;
    workspace.activate(0, window, cx);
    workspace.close(index, window, cx);
    ensure!(workspace.active == index && matches!(workspace.form, Some(Form::Close(..))));
    workspace.dismiss(window, cx);
    ensure!(workspace.tabs[index].dirty);
    workspace.close(index, window, cx);
    workspace.save_and_close(window, cx);
    ensure!(workspace.error && workspace.notice.contains("mixtes"));
    ensure!(workspace.tabs[index].dirty && workspace.tabs[index].editor == editor);
    let snapshot = workspace.tabs[index].buffer.read(cx).text_snapshot();
    let text = editor.read(cx).text(cx);
    workspace.activate(0, window, cx);
    workspace.saved(
        PendingSave {
            editor: editor.clone(),
            snapshot,
            close: Some(Default::default()),
        },
        text,
        window,
        cx,
    );
    ensure!(workspace.active == 0 && workspace.tabs.iter().all(|tab| tab.editor != editor));
    Ok(())
}

fn line_endings(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Result<()> {
    for (source, normalized) in [
        ("\u{feff}début\rfin", "\u{feff}début\nfin"),
        ("\r\n\n\r", "\n\n\n"),
        ("seul", "seul"),
        ("", ""),
    ] {
        let doc = workspace.create_document("new.txt".into(), PreparedText::new(source.into(), DocumentParent::Untracked), None, window, cx);
        ensure!(doc.converted_contents(language::LineEnding::Unix,cx)? == normalized);
        ensure!(doc.converted_contents(language::LineEnding::Windows,cx)? == normalized.replace('\n',"\r\n"));
        ensure!(doc.contents(false,cx)? == source);
    }
    for (index, raw) in ["a\nb\r\n", "a\rb\r", "a\r\nb\r\n", "a\nb\n"]
        .into_iter()
        .enumerate()
    {
        workspace.open_document(format!("end{index}"), raw.into(), window, cx);
        let document = &workspace.tabs[workspace.active];
        ensure!(document.contents(false, cx)? == raw && document.contents(true, cx)? == raw);
        document.editor.update(cx, |editor, cx| {
            editor.replace_text_in_range(None, "!", window, cx)
        });
        if index == 0 {
            ensure!(document.contents(false, cx).is_err());
            ensure!(document.contents(true, cx)? == "!a\nb\n");
        } else {
            ensure!(document.contents(false, cx)? == format!("!{raw}"));
        }
        document
            .editor
            .update(cx, |editor, cx| editor.undo(&Undo, window, cx));
        ensure!(document.contents(false, cx)? == raw);
        if index != 0 {
            let editor = document.editor.clone();
            editor.update(cx, |editor, cx| {
                editor.finalize_last_transaction(cx);
                editor.set_selected_text_range(0..4, window, cx);
                editor.replace_text_in_range(None, "x", window, cx);
            });
            let text = document.contents(false, cx)?;
            ensure!(text == "x");
            let saving = PendingSave {
                editor: editor.clone(),
                snapshot: document.buffer.read(cx).text_snapshot(),
                close: None,
            };
            workspace.saved(saving, text, window, cx);
            editor.update(cx, |editor, cx| editor.undo(&Undo, window, cx));
            let document = &workspace.tabs[workspace.active];
            ensure!(document.base == "x" && document.contents(false, cx)? == raw);
            let mut boundary = "a".repeat(storage::MAX as usize - 2);
            boundary.push('\n');
            ensure!(document.fits_formatted_text(&boundary));
            boundary.push('a');
            ensure!(document.fits_formatted_text(&boundary) == !raw.contains("\r\n"));
        }
    }
    Ok(())
}

fn unreadable_settings(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Result<()> {
    workspace.settings = WorkspaceSettings::default();
    workspace.project = Some(Project::local("fixture".into()));
    workspace.remember(cx);
    ensure!(workspace.settings.recent.is_none());
    ensure!(workspace.settings.begin_change(|_| {}).is_err());
    let remote = Remote::parse("test@example.invalid")?;
    workspace.start(
        Project::Server(remote),
        String::new(),
        Operation::List,
        None,
        window,
        cx,
    );
    ensure!(!workspace.busy && workspace.error && workspace.notice.contains("SSH"));
    workspace.project = None;
    Ok(())
}

fn failed_profile_write(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Result<()> {
    let remote = Remote::parse("test@example.invalid")?;
    workspace_settings::check_ordering()?;
    workspace.settings.readable = true;
    workspace.present(Form::Address, window, cx);
    let count = workspace.settings.servers.len();
    for address in [
        "bob@mac/work/one\ttwo",
        "bob@mac/work/current/../shared",
        "bob@mac/work ",
    ] {
        workspace
            .input
            .update(cx, |input, cx| input.set_text(address, window, cx));
        ensure!(workspace.apply(window, cx).is_err());
        ensure!(!workspace.busy && workspace.settings.servers.len() == count);
        ensure!(matches!(workspace.form, Some(Form::Address)));
    }
    workspace.dismiss(window, cx);
    workspace.settings.readable = false;
    let mut settings = WorkspaceSettings::default();
    settings.readable = true;
    let add = |candidate: &mut Settings| {
        candidate.servers.push(remote.clone());
        candidate.pins.insert(remote.endpoint(), "key".into());
    };
    let fail = |_: &Settings| anyhow::bail!("disk full");
    let write = settings.begin_change(add)?;
    ensure!(settings.finish_change(write.write(fail)).is_err());
    ensure!(settings.servers.is_empty() && settings.pins.is_empty());
    workspace.present(Form::Trust(remote.clone(), "key".into()), window, cx);
    workspace.dismiss(window, cx);
    let write = settings.begin_change(add)?;
    ensure!(settings.servers.is_empty() && settings.pins.is_empty());
    ensure!(settings.begin_change(add).is_err());
    settings.finish_change(write.write(|candidate| {
        ensure!(candidate.servers.len() == 1);
        Ok(())
    }))?;
    let write = settings.begin_change(|candidate| candidate.servers.clear())?;
    ensure!(settings.finish_change(write.write(fail)).is_err());
    ensure!(settings.servers == [remote] && settings.pins.len() == 1);
    Ok(())
}

fn filter_actions(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Result<()> {
    use view::PanelAction::{Editor, File, Heading};
    workspace.open_document("actions.txt".into(), "Lyon".into(), window, cx);
    let editor = workspace.tabs[workspace.active].editor.clone();
    editor.update(cx, |editor, cx| {
        editor.set_selected_text_range(0..4, window, cx);
        editor.replace_text_in_range(None, "Nice", window, cx);
    });
    workspace.present(Form::Find, window, cx);
    workspace
        .input
        .update(cx, |input, cx| input.set_text("draft", window, cx));
    workspace.present(Form::ActionFilter, window, cx);
    ensure!(workspace.header_title(false, false) == "Actions");
    ensure!(workspace.input.focus_handle(cx).is_focused(window));
    ensure!(!workspace.accepts_editor_commands(window, cx));
    ensure!(workspace.input.read(cx).text(cx).is_empty());
    let mut filter = |text: &str| {
        workspace
            .input
            .update(cx, |field, cx| field.set_text(text, window, cx));
        workspace.action_rows(cx)
    };
    ensure!(filter("unknown-action").is_empty());
    ensure!(
        filter("suiv ajout")
            == [
                ("Sélection", Heading),
                ("Ajouter l’occurrence suivante", Editor("SelectNext")),
            ]
    );
    ensure!(filter("RÉTABLIR") == filter("retablir"));
    for (query, expected, text) in [
        ("annuler", File("undo"), "Lyon"),
        ("retablir", File("redo"), "Nice"),
        ("enreg sous", File("copy-as"), "Nice"),
    ] {
        workspace.present(Form::ActionFilter, window, cx);
        workspace
            .input
            .update(cx, |field, cx| field.set_text(query, window, cx));
        workspace.submit_return(window, cx);
        ensure!(matches!(workspace.form, Some(Form::ActionFilter)));
        let rows = workspace.action_rows(cx);
        let [("Fichier", Heading), (_, action)] = rows.as_slice() else {
            anyhow::bail!("Expected one file action for {query}");
        };
        ensure!(*action == expected);
        workspace.command(*action, window, cx);
        ensure!(editor.read(cx).text(cx) == text && !workspace.compact_panel);
        if expected == File("copy-as") {
            ensure!(matches!(workspace.form, Some(Form::Copy)));
            ensure!(workspace.input.focus_handle(cx).is_focused(window));
            workspace.dismiss(window, cx);
        } else {
            ensure!(workspace.form.is_none() && editor.focus_handle(cx).is_focused(window));
        }
    }
    workspace.present(Form::Find, window, cx);
    ensure!(workspace.input.read(cx).text(cx) == "draft");
    workspace.dismiss(window, cx);
    eprintln!("ZED_IOS_ACTIONS_OK");
    Ok(())
}

fn resume_find(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Result<()> {
    workspace.open_document(
        "postures.txt".into(),
        "repere un\n🦀\nrepere deux".into(),
        window,
        cx,
    );
    let original = workspace.active;
    workspace.present(Form::Find, window, cx);
    workspace
        .input
        .update(cx, |field, cx| field.set_text("repere", window, cx));
    workspace.refresh_find(window, cx);
    let editor = &workspace.tabs[original].editor;
    ensure!(
        workspace
            .search
            .as_ref()
            .context("missing initial count")?
            .position()
            == "1/2"
    );
    ensure!(
        editor
            .update(cx, |editor, cx| editor
                .selected_text_range(false, window, cx))
            .map(|selection| selection.range)
            == Some(0..6)
    );
    workspace.input.update(cx, |field, cx| {
        field.set_text("repere deux", window, cx);
        field.set_selected_text_range(7..11, window, cx);
    });
    workspace.refresh_find(window, cx);
    ensure!(
        workspace
            .search
            .as_ref()
            .context("missing suffix count")?
            .position()
            == "1/1"
    );
    ensure!(workspace.input.focus_handle(cx).is_focused(window));
    ensure!(
        workspace
            .input
            .update(cx, |field, cx| field.selected_text_range(false, window, cx))
            .map(|selection| selection.range)
            == Some(7..11)
    );
    let editor = &workspace.tabs[original].editor;
    ensure!(
        editor
            .update(cx, |editor, cx| editor
                .selected_text_range(false, window, cx))
            .map(|selection| selection.range)
            == Some(13..24)
    );
    ensure!(
        editor
            .read(cx)
            .text_highlights(editor::HighlightKey::BufferSearchHighlights, cx)
            .is_some_and(|(style, ranges)| style.underline.is_some() && ranges.len() == 1)
    );
    workspace.toggle(Panel::Actions, window, cx);
    if Workspace::wide(window) {
        ensure!(matches!(workspace.form, Some(Form::Find)));
        workspace.toggle(Panel::Files, window, cx);
    }
    ensure!(workspace.form.is_none());
    workspace.open_document("elsewhere.txt".into(), String::new(), window, cx);
    workspace.present(Form::Find, window, cx);
    ensure!(workspace.input.read(cx).text(cx).is_empty());
    workspace.dismiss(window, cx);
    workspace.activate(original, window, cx);
    workspace.present(Form::Find, window, cx);
    ensure!(workspace.input.read(cx).text(cx) == "repere deux");
    ensure!(
        workspace
            .input
            .update(cx, |field, cx| field.selected_text_range(false, window, cx))
            .map(|selection| selection.range)
            == Some(7..11)
    );
    workspace.apply(window, cx)?;
    ensure!(
        workspace.tabs[original]
            .editor
            .update(cx, |editor, cx| editor
                .selected_text_range(false, window, cx))
            .map(|selection| selection.range)
            == Some(13..24)
    );
    workspace.dismiss(window, cx);
    workspace.close(original, window, cx);
    workspace.open_document("postures.txt".into(), String::new(), window, cx);
    workspace.present(Form::Find, window, cx);
    ensure!(workspace.input.read(cx).text(cx).is_empty());
    workspace.dismiss(window, cx);
    Ok(())
}

fn literal_find(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Result<()> {
    for name in ["find-a", "find-b"] {
        workspace.open_document(name.into(), "🦀x x  ".into(), window, cx);
        for (query, expected) in [
            ("x", 2..3),
            ("x", 4..5),
            (" x", 3..5),
            ("  ", 5..7),
            ("🦀", 0..2),
            ("x", 2..3),
        ] {
            workspace.compact_panel = true;
            workspace.present(Form::Find, window, cx);
            ensure!(!workspace.compact_panel && workspace.header_title(false, false) == "Chercher");
            ensure!(workspace.header_title(true, false) == name);
            workspace
                .input
                .update(cx, |field, cx| field.set_text(query, window, cx));
            workspace.apply(window, cx)?;
            ensure!(
                matches!(workspace.form, Some(Form::Find))
                    && workspace.input.focus_handle(cx).is_focused(window)
            );
            let editor = &workspace.tabs[workspace.active].editor;
            ensure!(
                editor
                    .update(cx, |editor, cx| editor
                        .selected_text_range(false, window, cx))
                    .map(|selection| selection.range)
                    == Some(expected)
            );
            workspace.dismiss(window, cx);
        }
    }
    for form in [Form::Extensions, Form::Address] {
        workspace.present(form, window, cx);
        ensure!(workspace.header_title(false, false) != "Zed");
        workspace.dismiss(window, cx);
    }
    Ok(())
}

fn navigate_find(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Result<()> {
    use super::search::Direction::{Next, Previous};
    use editor::HighlightKey::{BufferSearchHighlights, SelectedTextHighlight};
    workspace.open_document("navigation.txt".into(), "🦀x x".into(), window, cx);
    let editor = workspace.tabs[workspace.active].editor.clone();
    workspace.present(Form::Find, window, cx);
    workspace
        .input
        .update(cx, |field, cx| field.set_text("x", window, cx));
    workspace.refresh_find(window, cx);
    ensure!(
        workspace
            .search
            .as_ref()
            .context("missing count")?
            .position()
            == "1/2"
    );
    for (direction, position, expected) in [
        (Previous, "2/2", 4..5),
        (Next, "1/2", 2..3),
        (Next, "2/2", 4..5),
        (Previous, "1/2", 2..3),
    ] {
        workspace.navigate_find(direction, window, cx)?;
        ensure!(
            workspace
                .search
                .as_ref()
                .context("missing count")?
                .position()
                == position
        );
        ensure!(workspace.input.focus_handle(cx).is_focused(window));
        ensure!(
            editor
                .update(cx, |editor, cx| editor
                    .selected_text_range(false, window, cx))
                .map(|selection| selection.range)
                == Some(expected)
        );
        let editor = editor.read(cx);
        ensure!(editor.has_background_highlights(BufferSearchHighlights));
        ensure!(!editor.has_background_highlights(SelectedTextHighlight));
        ensure!(
            editor
                .text_highlights(BufferSearchHighlights, cx)
                .is_some_and(|(style, ranges)| style.underline.is_some() && ranges.len() == 1)
        );
    }
    editor.update(cx, |editor, cx| editor.set_text("🦀x", window, cx));
    workspace.navigate_find(Next, window, cx)?;
    ensure!(workspace.search.as_ref().context("stale count")?.position() == "1/1");
    workspace
        .input
        .update(cx, |field, cx| field.set_text("absent", window, cx));
    ensure!(workspace.navigate_find(Previous, window, cx).is_err());
    ensure!(workspace.search.as_ref().context("empty count")?.position() == "0/0");
    ensure!(
        !editor
            .read(cx)
            .has_background_highlights(BufferSearchHighlights)
    );
    workspace
        .input
        .update(cx, |field, cx| field.set_text("🦀", window, cx));
    workspace.navigate_find(Previous, window, cx)?;
    workspace.dismiss(window, cx);
    ensure!(workspace.search.is_none());
    ensure!(
        editor
            .read(cx)
            .text_highlights(BufferSearchHighlights, cx)
            .is_none()
    );
    ensure!(
        !editor
            .read(cx)
            .has_background_highlights(BufferSearchHighlights)
    );
    Ok(())
}

fn folded_targets(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Result<()> {
    use editor::MultiBufferOffset;
    workspace.open_document(
        "folded.txt".into(),
        "a\n  foo\n  bar\nfoo".into(),
        window,
        cx,
    );
    let editor = workspace.tabs[workspace.active].editor.clone();
    editor.update(cx, |editor, cx| {
        editor.set_selected_text_range(5..5, window, cx)
    });
    for _ in 0..2 {
        editor.update(cx, |editor, cx| {
            editor.fold_ranges(
                vec![MultiBufferOffset(1)..MultiBufferOffset(13)],
                false,
                window,
                cx,
            );
        });
        ensure!(
            !editor
                .update(cx, |editor, cx| editor.display_text(cx))
                .contains("bar")
        );
        workspace.present(Form::Find, window, cx);
        if workspace.input.read(cx).is_empty(cx) {
            workspace
                .input
                .update(cx, |field, cx| field.set_text("foo", window, cx));
            workspace.refresh_find(window, cx);
        }
        ensure!(
            workspace
                .search
                .as_ref()
                .context("missing folded count")?
                .position()
                == "1/2"
        );
        ensure!(
            editor
                .update(cx, |editor, cx| editor
                    .selected_text_range(false, window, cx))
                .map(|selection| selection.range)
                == Some(4..7)
        );
        ensure!(
            editor
                .update(cx, |editor, cx| editor.display_text(cx))
                .contains("bar")
        );
        workspace.dismiss(window, cx);
    }
    workspace.open_document("fold.html".into(), "a <hidden> z".into(), window, cx);
    let editor = workspace.tabs[workspace.active].editor.clone();
    for diagnostic in [false, true] {
        editor.update(cx, |editor, cx| {
            editor.fold_ranges(
                vec![MultiBufferOffset(1)..MultiBufferOffset(11)],
                false,
                window,
                cx,
            )
        });
        ensure!(
            !editor
                .update(cx, |editor, cx| editor.display_text(cx))
                .contains("hidden")
        );
        if diagnostic {
            workspace.check_diagnostic(window, cx)?;
        } else {
            workspace.present(Form::Find, window, cx);
            workspace
                .input
                .update(cx, |field, cx| field.set_text("hidden", window, cx));
            workspace.apply(window, cx)?;
            workspace.dismiss(window, cx);
        }
        ensure!(
            editor
                .update(cx, |editor, cx| editor.display_text(cx))
                .contains("hidden")
        );
    }
    let nested = (0..256)
        .map(|indent| format!("{}x", " ".repeat(indent)))
        .collect::<Vec<_>>()
        .join("\n");
    workspace.open_document("nested.txt".into(), nested, window, cx);
    workspace.command(view::PanelAction::Editor("FoldAll"), window, cx);
    ensure!(workspace.error && workspace.notice.contains("tout replier"));
    ensure!(workspace.pending_command.is_none());
    Ok(())
}

thread_local! {
    static KEYBOARD_REQUESTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static FILTER_TAPPED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static COMMAND_TAPPED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static FIND_RENDERED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static EDITOR_TAPPED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(super) fn keyboard_requested() {
    KEYBOARD_REQUESTED.set(true);
}

fn persisted_session(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Result<Session> {
    let name = format!("Workspace-{}", uuid::Uuid::new_v4());
    storage::new_project(&name)?;
    let dir = storage::projects().join(&name);
    let result = (|| -> Result<Session> {
        let project = Project::local(name.clone());
        storage::perform(&project, "a.txt", &Operation::Copy("🦀 text".into()), None)?;
        let missing: Vec<_> = (0..11).map(|index| format!("missing-{index}")).collect();
        let first = Session::read(name.clone(), "a.txt".into(), missing)?;
        workspace.restore_session(first, window, cx);
        for path in ["b.txt", "c.txt"] {
            storage::perform(&project, path, &Operation::NewFile, None)?;
            workspace.open_document(path.into(), String::new(), window, cx);
        }
        workspace.activate(0, window, cx);
        let second = Session::read(name.clone(), "a.txt".into(), workspace.session_paths())?;
        ensure!(second.skipped.len() == 9);
        ensure!(
            second
                .documents
                .iter()
                .map(|(path, _)| path.as_str())
                .eq(["a.txt", "b.txt", "c.txt"])
        );
        for index in 3..=MAX_RESTORED_TABS {
            workspace.open_document(format!("tab-{index}"), String::new(), window, cx);
        }
        ensure!(workspace.session_paths().last() == Some(&workspace.tabs[workspace.active].path));
        workspace.tabs.clear();
        let settings = Settings {
            recent: Some((name, "a.txt".into())),
            open_tabs: vec!["missing.txt".into(), "a.txt".into(), "a.txt".into()],
            ..Default::default()
        };
        let path = dir.join("fixture.json");
        storage::atomic(&path, &serde_json::to_vec(&settings)?)?;
        let restored: Settings = serde_json::from_slice(&std::fs::read(path)?)?;
        let (project, active) = restored.recent.context("missing session")?;
        Session::read(project, active, restored.open_tabs)
    })();
    if result.is_err() {
        std::fs::remove_dir_all(dir)?;
    }
    result
}

pub(super) fn start_touch_test(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Result<()> {
    workspace.settings = WorkspaceSettings::default();
    let session = persisted_session(workspace, window, cx)?;
    workspace.restore_session(session, window, cx);
    ensure!(workspace.tabs.len() == 1 && workspace.tabs[0].path == "a.txt");
    ensure!(workspace.error && workspace.skipped == ["missing.txt"]);
    workspace.notice.clear();
    workspace.touch_test = true;
    workspace.panel = Panel::Actions;
    workspace.compact_panel = true;
    window.dismiss_virtual_keyboard();
    cx.notify();
    Ok(())
}

pub(super) fn tap(position: gpui::Point<gpui::Pixels>, window: &mut Window, cx: &mut App) {
    for phase in [gpui::TouchPhase::Started, gpui::TouchPhase::Ended] {
        window.dispatch_event(
            gpui::PlatformInput::Touch(gpui::TouchEvent {
                id: gpui::TouchId(1),
                phase,
                position,
                predicted_position: None,
                force: None,
            }),
            cx,
        );
    }
}

pub(super) fn tap_filter(header: gpui::Div) -> gpui::Div {
    header.on_children_prepainted(|bounds, window, _| {
        if let Some(button) = bounds.last()
            && !FILTER_TAPPED.replace(true)
        {
            assert!(button.size.width >= px(44.) && button.size.height >= px(44.));
            let position = button.center();
            window.on_next_frame(move |window, cx| {
                tap(position, window, cx);
                window.on_next_frame(|window, cx| {
                    let workspace = window
                        .root::<Workspace>()
                        .flatten()
                        .expect("smoke workspace");
                    let workspace = workspace.read(cx);
                    assert!(matches!(workspace.form, Some(Form::ActionFilter)));
                    let input = workspace.input.clone();
                    assert!(input.focus_handle(cx).is_focused(window));
                    input.update(cx, |field, cx| {
                        field.replace_text_in_range(None, "tout selec", window, cx);
                        field.set_selected_text_range(5..10, window, cx);
                        field.replace_text_in_range(None, "\n", window, cx);
                    });
                    assert_eq!(input.read(cx).text(cx), "tout selec");
                });
            });
        }
    })
}

pub(super) fn tap_command(row: gpui::Div) -> gpui::Div {
    row.on_children_prepainted(|bounds, window, _| {
        if let Some(label) = bounds.first()
            && !COMMAND_TAPPED.replace(true)
        {
            let position = label.center();
            window.on_next_frame(move |window, cx| tap(position, window, cx));
        }
    })
}

pub(super) fn check_find_bar(bar: gpui::Div) -> gpui::Div {
    bar.on_children_prepainted(|bounds, window, _| {
        FIND_MENU.set(bounds.get(1).map(|p| p.center()));
        assert!(bounds.len() >= 3);
        assert!(
            bounds
                .first()
                .is_some_and(|field| field.size.width >= px(64.))
        );
        for target in bounds.iter().rev().take(2) {
            assert!(target.size.width >= px(44.) && target.size.height >= px(44.));
            assert!(
                target.right() <= window.viewport_size().width - window.insets().safe_area.right
            );
        }
    })
}

pub(super) fn tap_editor(field: gpui::Div, editor: Entity<Editor>, finding: bool) -> gpui::Div {
    field.on_children_prepainted(move |bounds, window, _| {
        if finding && !FIND_RENDERED.replace(true) {
            assert!(
                bounds
                    .first()
                    .is_some_and(|field| field.size.height > px(0.))
            );
            let editor = editor.clone();
            window.on_next_frame(move |window, cx| {
                let workspace = window
                    .root::<Workspace>()
                    .flatten()
                    .expect("smoke workspace");
                EditorCommands::for_window(window)
                    .expect("UIKit view")
                    .check_enabled(false)
                    .expect("Find must disable editor shortcuts");
                let input = workspace.read(cx).input.clone();
                assert!(input.focus_handle(cx).is_focused(window));
                input.update(cx, |field, cx| {
                    field.replace_text_in_range(None, "te\nxt", window, cx);
                });
                assert!(matches!(workspace.read(cx).form, Some(Form::Find)));
                assert_eq!(input.read(cx).text(cx), "te\nxt");
                input.update(cx, |field, cx| {
                    field.set_text("text", window, cx);
                    field.set_selected_text_range(1..3, window, cx);
                    field.replace_text_in_range(None, "\n", window, cx);
                });
                window.on_next_frame(move |window, cx| {
                    assert!(workspace.read(cx).form.is_none());
                    assert_eq!(input.read(cx).text(cx), "text");
                    let selection = editor.update(cx, |editor, cx| {
                        editor.selected_text_range(false, window, cx)
                    });
                    assert_eq!(selection.map(|selection| selection.range), Some(3..7));
                    window
                        .spawn(cx, async move |cx| {
                            match save_and_close_on_disk(workspace.downgrade(), cx).await {
                                Ok(()) => {
                                    eprintln!("ZED_IOS_WORKSPACE_OK");
                                    eprintln!("ZED_IOS_WINDOW_OK");
                                }
                                Err(error) => eprintln!("Smoke failed: {error:#}"),
                            }
                        })
                        .detach();
                });
            });
        }
        if let Some(field) = bounds.first()
            && !EDITOR_TAPPED.replace(true)
        {
            let position = field.center();
            let editor = editor.clone();
            window.on_next_frame(move |window, cx| {
                let selection = editor.update(cx, |editor, cx| {
                    editor.selected_text_range(false, window, cx)
                });
                assert_eq!(selection.map(|selection| selection.range), Some(0..7));
                window.dismiss_virtual_keyboard();
                KEYBOARD_REQUESTED.set(false);
                tap(position, window, cx);
                assert!(KEYBOARD_REQUESTED.get());
                assert!(editor.focus_handle(cx).is_focused(window));
                let workspace = window
                    .root::<Workspace>()
                    .flatten()
                    .expect("smoke workspace");
                window.on_next_frame(move |window, cx| {
                    workspace.update(cx, |workspace, cx| {
                        workspace.present(Form::Find, window, cx)
                    });
                });
            });
        }
    })
}

async fn background_find(
    view: &gpui::WeakEntity<Workspace>,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    view.update_in(cx, |workspace, window, cx| -> Result<()> {
        workspace.open_document("long.txt".into(), "a b\n".repeat(17_000), window, cx);
        workspace.tabs[workspace.active]
            .editor
            .update(cx, |editor, cx| {
                editor.set_selected_text_range(14..14, window, cx);
            });
        workspace.present(Form::Find, window, cx);
        workspace
            .input
            .update(cx, |field, cx| field.set_text("a", window, cx));
        workspace.submit_return(window, cx);
        ensure!(workspace.form.is_some());
        workspace
            .input
            .update(cx, |field, cx| field.set_text("b", window, cx));
        workspace.refresh_find(window, cx);
        ensure!(
            workspace
                .search
                .as_ref()
                .context("missing find")?
                .position()
                == "…"
        );
        workspace.navigate_find(search::Direction::Next, window, cx)?;
        workspace.navigate_find(search::Direction::Previous, window, cx)?;
        workspace.navigate_find(search::Direction::Previous, window, cx)?;
        Ok(())
    })??;
    for _ in 0..200 {
        cx.background_executor()
            .timer(std::time::Duration::from_millis(10))
            .await;
        if view.read_with(cx, |workspace, _| {
            workspace
                .search
                .as_ref()
                .is_some_and(|search| search.position() == "3/17000")
        })? {
            break;
        }
    }
    view.update_in(cx, |workspace, window, cx| -> Result<()> {
        ensure!(
            workspace
                .search
                .as_ref()
                .context("pending find")?
                .position()
                == "3/17000"
        );
        let tab = &workspace.tabs[workspace.active];
        ensure!(tab.query == "b");
        ensure!(
            tab.editor
                .update(cx, |editor, cx| editor
                    .selected_text_range(false, window, cx))
                .map(|selection| selection.range)
                == Some(10..11)
        );
        ensure!(matches!(workspace.form, Some(Form::Find)));
        workspace.dismiss(window, cx);
        workspace.close(workspace.active, window, cx);
        Ok(())
    })?
}

async fn wait_for_storage(
    view: &gpui::WeakEntity<Workspace>,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    for _ in 0..1000 {
        if !view.read_with(cx, |workspace, _| workspace.busy)? {
            return Ok(());
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(10))
            .await;
    }
    anyhow::bail!("Storage did not finish")
}

async fn reopen_after_parent_swap(
    view: &gpui::WeakEntity<Workspace>,
    directory: &std::path::Path,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    let source = directory.join("src");
    let previous = directory.join("previous");
    std::fs::create_dir(&source)?;
    std::fs::write(source.join("config"), "template")?;
    view.update_in(cx, |workspace, window, cx| {
        workspace.choose("src/config".into(), false, window, cx);
    })?;
    wait_for_storage(view, cx).await?;
    std::fs::rename(&source, &previous)?;
    std::fs::create_dir(&source)?;
    std::fs::write(source.join("config"), "template")?;
    let original = view.update_in(cx, |workspace, window, cx| -> Result<_> {
        let tab = workspace.tabs.first().context("missing original")?;
        let original = tab.parent.clone();
        workspace.close(0, window, cx);
        ensure!(workspace.tabs.is_empty());
        workspace.choose("src/config".into(), false, window, cx);
        Ok(original)
    })??;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |workspace, window, cx| -> Result<()> {
        let tab = workspace.tabs.first().context("missing reopened file")?;
        ensure!(tab.parent != original);
        tab.editor.update(cx, |editor, cx| {
            editor.set_selected_text_range(0..8, window, cx);
            editor.replace_text_in_range(None, "edited", window, cx);
        });
        workspace.save(window, cx);
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    ensure!(std::fs::read_to_string(previous.join("config"))? == "template");
    ensure!(std::fs::read_to_string(source.join("config"))? == "edited");
    view.update_in(cx, |workspace, window, cx| -> Result<()> {
        workspace.close(0, window, cx);
        ensure!(workspace.tabs.is_empty() && !workspace.error);
        Ok(())
    })??;
    Ok(())
}

async fn wait_for_history(
    responder: &objc2_ui_kit::UIView,
    undo: bool,
    redo: bool,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    for _ in 0..200 {
        if responder.isFirstResponder()
            && let Some(manager) = responder.undoManager()
            && (manager.canUndo(), manager.canRedo()) == (undo, redo)
        {
            return Ok(());
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(10))
            .await;
    }
    anyhow::bail!("Expected first responder history undo={undo} redo={redo}")
}

async fn editor_shortcuts(
    view: &gpui::WeakEntity<Workspace>,
    directory: &std::path::Path,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    let path = directory.join("keys.txt");
    std::fs::write(&path, "🦀 Lyon\r\n")?;
    let commands = view
        .update_in(cx, |workspace, window, cx| {
            workspace.choose("keys.txt".into(), false, window, cx);
            EditorCommands::for_window(window)
        })?
        .context("Missing UIKit view")?;
    wait_for_storage(view, cx).await?;
    let editor_id = view.update_in(cx, |workspace, window, cx| -> Result<_> {
        let tab = workspace.tabs.first().context("Missing shortcut fixture")?;
        ensure!(tab.path == "keys.txt" && !tab.dirty);
        let editor = tab.editor.clone();
        for form in [
            Form::Find,
            Form::ActionFilter,
            Form::Close(editor.clone(), tab.path.clone(), Default::default()),
        ] {
            workspace.present(form, window, cx);
            workspace.focus(window, cx);
            ensure!(!workspace.accepts_editor_commands(window, cx));
            workspace.dismiss(window, cx);
        }
        ensure!(workspace.compact_panel && window.focused(cx).is_none());
        workspace.toggle(Panel::Actions, window, cx);
        ensure!(workspace.accepts_editor_commands(window, cx));
        window.blur(cx);
        ensure!(!workspace.accepts_editor_commands(window, cx));
        workspace.focus(window, cx);
        editor.update(cx, |editor, cx| {
            editor.set_selected_text_range(3..7, window, cx);
            editor.replace_text_in_range(None, "Nice", window, cx);
            editor.finalize_last_transaction(cx);
            editor.replace_text_in_range(None, " !", window, cx);
        });
        window.request_virtual_keyboard();
        Ok(editor.entity_id())
    })??;
    // The text responder can still route commands to the previous tab until paint.
    for _ in 0..200 {
        if commands.check_enabled(true).is_ok() && commands.responder_ready(editor_id) {
            break;
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(10))
            .await;
    }
    commands.check_enabled(true)?;
    ensure!(
        commands.responder_ready(editor_id),
        "Missing text responder for {editor_id:?}"
    );
    view.update_in(cx, |_, window, cx| -> Result<()> {
        let mut names = window
            .available_actions(cx)
            .into_iter()
            .map(|action| action.name())
            .collect::<Vec<_>>();
        names.sort_unstable();
        storage::atomic(
            &storage::data().join("qa-focused.json"),
            &serde_json::to_vec(&names)?,
        )?;
        Ok(())
    })??;
    let check = |cx: &mut gpui::AsyncWindowContext, expected: &str, dirty: bool| {
        view.read_with(cx, |workspace, cx| -> Result<()> {
            let tab = workspace.tabs.first().context("Lost shortcut fixture")?;
            let actual = tab.editor.read(cx).text(cx);
            ensure!(actual == expected, "Expected {expected:?}, got {actual:?}");
            ensure!(
                tab.dirty == dirty,
                "Expected dirty={dirty} for {expected:?}"
            );
            Ok(())
        })?
    };
    check(cx, "🦀 Nice !\n", true)?;
    let responder = view.update_in(cx, |workspace, window, cx| -> Result<_> {
        use objc2::runtime::NSObjectProtocol;
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};

        let handle = HasWindowHandle::window_handle(window)
            .ok()
            .context("Missing window handle")?;
        let RawWindowHandle::UiKit(handle) = handle.as_raw() else {
            anyhow::bail!("Missing UIKit window")
        };
        // SAFETY: GPUI lends its UIView on the main thread. Retain the text responder
        // so we can deliver a queued edit outside the GPUI update, before repaint.
        let root = unsafe { handle.ui_view.cast::<objc2_ui_kit::UIView>().as_ref() };
        let responder = root
            .subviews()
            .to_vec()
            .into_iter()
            .find(|child| {
                child.isFirstResponder() && child.respondsToSelector(objc2::sel!(deleteBackward))
            })
            .context("Missing UIKit text responder")?;
        workspace.toggle(Panel::Files, window, cx);
        ensure!(workspace.compact_panel && workspace.panel == Panel::Files);
        ensure!(!workspace.accepts_editor_commands(window, cx));
        Ok(responder)
    })??;
    // SAFETY: The first responder above implements UIKeyInput's void deleteBackward.
    let queued_delete = || unsafe {
        let _: () = objc2::msg_send![&*responder, deleteBackward];
    };
    queued_delete();
    check(cx, "🦀 Nice !\n", true)?;
    view.update_in(cx, |workspace, window, cx| -> Result<()> {
        // The panel now accepts physical keyboard shortcuts. A queued UIKit
        // text command must still leave the hidden editor untouched.
        ensure!(workspace.tree_focus.is_focused(window));
        ensure!(!workspace.accepts_editor_commands(window, cx));
        workspace.toggle(Panel::Files, window, cx);
        ensure!(!workspace.compact_panel && workspace.accepts_editor_commands(window, cx));
        let remote = Remote::parse("test@example.invalid")?;
        workspace.present(Form::Trust(remote, "key".into()), window, cx);
        workspace.focus(window, cx);
        ensure!(!workspace.accepts_editor_commands(window, cx));
        Ok(())
    })??;
    queued_delete();
    check(cx, "🦀 Nice !\n", true)?;
    view.update_in(cx, |workspace, window, cx| -> Result<()> {
        ensure!(window.focused(cx).is_none());
        workspace.dismiss(window, cx);
        ensure!(workspace.accepts_editor_commands(window, cx));
        window.request_virtual_keyboard();
        Ok(())
    })??;
    // Send before the next paint to exercise the live guard on stale registration.
    view.update_in(cx, |workspace, _, _| workspace.file_menu_open = true)?;
    commands.send(Command::Undo)?;
    responder
        .undoManager()
        .context("Missing undo manager")?
        .undo();
    check(cx, "🦀 Nice !\n", true)?;
    view.update_in(cx, |workspace, _, _| workspace.file_menu_open = false)?;
    for (command, expected, dirty) in [
        (Command::Undo, "🦀 Nice\n", true),
        (Command::Undo, "🦀 Lyon\n", false),
        (Command::Redo, "🦀 Nice\n", true),
        (Command::Redo, "🦀 Nice !\n", true),
    ] {
        commands.send(command)?;
        check(cx, expected, dirty).with_context(|| format!("After {command:?}"))?;
    }
    commands.send(Command::Save)?;
    wait_for_storage(view, cx).await?;
    ensure!(std::fs::read(&path)? == "🦀 Nice !\r\n".as_bytes());
    check(cx, "🦀 Nice !\n", false)?;
    // UIKit can bypass the key command selectors and ask the text responder
    // for its undo manager, including when a saved tab is clean.
    wait_for_history(&responder, true, false, cx).await?;
    let history = responder.undoManager().context("Missing saved history")?;
    history.undo();
    check(cx, "🦀 Nice\n", true)?;
    wait_for_history(&responder, true, true, cx).await?;
    history.undo();
    check(cx, "🦀 Lyon\n", true)?;
    wait_for_history(&responder, false, true, cx).await?;
    history.redo();
    check(cx, "🦀 Nice\n", true)?;
    wait_for_history(&responder, true, true, cx).await?;
    history.redo();
    check(cx, "🦀 Nice !\n", false)?;
    wait_for_history(&responder, true, false, cx).await?;
    let second_id = view.update_in(cx, |workspace, window, cx| -> Result<_> {
        workspace.open_document("history.txt".into(), String::new(), window, cx);
        workspace.edit("x", window, cx);
        window.request_virtual_keyboard();
        let tab = workspace.tabs.get(1).context("Missing second tab")?;
        Ok(tab.editor.entity_id())
    })??;
    // The old manager can still be returned until the next paint.
    ensure!(
        !commands.responder_ready(second_id),
        "Previous history reported ready for the new tab"
    );
    history.undo();
    view.read_with(cx, |workspace, cx| -> Result<()> {
        let tab = workspace
            .tabs
            .get(workspace.active)
            .context("Missing second tab")?;
        ensure!(tab.editor.read(cx).text(cx) == "x");
        Ok(())
    })??;
    for _ in 0..200 {
        if !history.canUndo() {
            break;
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(10))
            .await;
    }
    ensure!(!history.canUndo() && !history.canRedo());
    wait_for_history(&responder, true, false, cx).await?;
    ensure!(commands.responder_ready(second_id));
    let second = responder.undoManager().context("Missing second history")?;
    second.undo();
    wait_for_history(&responder, false, true, cx).await?;
    view.update_in(cx, |workspace, window, cx| workspace.edit("y", window, cx))?;
    wait_for_history(&responder, true, false, cx).await?;
    second.undo();
    wait_for_history(&responder, false, true, cx).await?;
    view.update_in(cx, |workspace, window, cx| workspace.close(1, window, cx))?;
    wait_for_history(&responder, true, false, cx).await?;
    ensure!(!second.canUndo() && !second.canRedo());
    check(cx, "🦀 Nice !\n", false)?;
    view.update_in(cx, |workspace, window, cx| -> Result<()> {
        workspace.close(0, window, cx);
        ensure!(workspace.tabs.is_empty());
        workspace.choose("keys.txt".into(), false, window, cx);
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    check(cx, "🦀 Nice !\n", false)?;
    view.update_in(cx, |workspace, window, cx| {
        workspace.close(0, window, cx);
        window.dismiss_virtual_keyboard();
    })?;
    std::fs::remove_file(path)?;
    eprintln!("ZED_IOS_SHORTCUTS_OK");
    Ok(())
}

fn palette_edits(
    view: &gpui::WeakEntity<Workspace>,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    let editor = view.update_in(cx, |workspace, window, cx| -> Result<_> {
        let editor = workspace.tabs[workspace.active].editor.clone();
        editor.update(cx, |editor, cx| {
            editor.set_selected_text_range(4..4, window, cx);
        });
        let (_, indent) = workspace
            .action_rows(cx)
            .into_iter()
            .find(|(title, _)| *title == "Indenter")
            .context("Missing Indenter")?;
        workspace.command(indent, window, cx);
        Ok(editor)
    })??;
    let folded = "a\n  keep foo\nb\n  keep foo";
    view.update_in(cx, |workspace, window, cx| -> Result<()> {
        ensure!(editor.read(cx).text(cx) == "    🦀 text");
        workspace.edit("undo", window, cx);
        ensure!(editor.read(cx).text(cx) == "🦀 text");
        editor.update(cx, |editor, cx| {
            editor.set_text(folded, window, cx);
            editor.finalize_last_transaction(cx);
        });
        Ok(())
    })??;
    for (name, expected) in [
        ("Indent", "a\n    keep foo\nb\n  keep foo"),
        ("SelectNext", "a\n  keep X\nb\n  keep X"),
    ] {
        view.update_in(cx, |workspace, window, cx| {
            editor.update(cx, |editor, cx| {
                editor.set_selected_text_range(9..12, window, cx);
            });
            workspace.command(view::PanelAction::Editor("FoldAll"), window, cx);
        })?;
        view.update_in(cx, |workspace, window, cx| -> Result<()> {
            ensure!(
                !editor
                    .update(cx, |editor, cx| editor.display_text(cx))
                    .contains("foo")
            );
            workspace.command(view::PanelAction::Editor(name), window, cx);
            Ok(())
        })??;
        view.update_in(cx, |workspace, window, cx| -> Result<()> {
            if name == "SelectNext" {
                workspace.edit("X", window, cx);
            }
            ensure!(editor.read(cx).text(cx) == expected, "After {name}");
            workspace.edit("undo", window, cx);
            ensure!(editor.read(cx).text(cx) == folded);
            Ok(())
        })??;
    }
    view.update_in(cx, |workspace, window, cx| -> Result<()> {
        workspace.edit("undo", window, cx);
        ensure!(editor.read(cx).text(cx) == "🦀 text");
        editor.update(cx, |editor, cx| {
            editor.set_selected_text_range(3..7, window, cx);
        });
        Ok(())
    })?
}

async fn save_and_close_on_disk(
    view: gpui::WeakEntity<Workspace>,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    let Some(project @ Project::Local(_)) =
        view.read_with(cx, |workspace, _| workspace.project.clone())?
    else {
        anyhow::bail!("Missing local session")
    };
    ensure!(project.name().starts_with("Workspace-"));
    let directory = storage::projects().join(project.name());
    let result = async {
        let path = directory.join("a.txt");
        palette_edits(&view, cx)?;
        view.update_in(cx, |workspace, window, cx| {
            workspace.edit("draft", window, cx);
        })?;
        view.read_with(cx, |workspace, cx| -> Result<()> {
            let tab = workspace.tabs.first().context("missing edited tab")?;
            let actual = tab.editor.read(cx).text(cx);
            ensure!(actual == "🦀 draft", "Unexpected draft {actual:?}");
            Ok(())
        })??;
        for (replacement, edit, expected, draft) in [
            (Some("external"), false, "external", Some("🦀 draft")),
            (Some("🦀 text"), true, "🦀 draft", Some("🦀 draft!")),
            (None, false, "🦀 draft!", None),
        ] {
            if let Some(text) = replacement {
                std::fs::write(&path, text)?;
            }
            view.update_in(cx, |workspace, window, cx| -> Result<()> {
                ensure!(workspace.tabs.first().is_some_and(|tab| tab.dirty));
                workspace.close(0, window, cx);
                ensure!(matches!(workspace.form, Some(Form::Close(..))));
                workspace.save_and_close(window, cx);
                ensure!(workspace.busy && workspace.tabs.len() == 1);
                if edit {
                    workspace.edit("!", window, cx);
                }
                Ok(())
            })??;
            wait_for_storage(&view, cx).await?;
            let actual = std::fs::read_to_string(&path)?;
            view.read_with(cx, |workspace, cx| -> Result<()> {
                ensure!(
                    actual == expected,
                    "Expected {expected:?} on disk, got {actual:?} ({})",
                    workspace.notice
                );
                ensure!(!workspace.busy);
                if let Some(draft) = draft {
                    let tab = workspace.tabs.first().context("lost draft")?;
                    ensure!(workspace.error && tab.dirty);
                    ensure!(tab.editor.read(cx).text(cx) == draft);
                } else {
                    ensure!(!workspace.error && workspace.tabs.is_empty());
                }
                Ok(())
            })??;
        }
        reopen_after_parent_swap(&view, &directory, cx).await?;
        editor_shortcuts(&view, &directory, cx).await?;
        native_palette(&view, cx).await?;
        git_block_buttons(&view, cx).await?;
        git_documents_smoke::batch(&view,cx).await?;
        if let Some(base) = smoke::sync_fixture()? {
            clone_buttons(&view, &project, &base, cx).await?;
        }
        agent_buttons(&view, cx).await?;
        thread_buttons(&view, &directory, cx).await?;
        pane_buttons(&view, &directory, cx).await?;
        tab_buttons(&view, &directory, cx).await?;
        if let Ok(port) = std::env::var("ZED_DUO_TEST_AGENT") {
            stream_buttons(&view, &directory, port.parse()?, cx).await?;
            tool_buttons(&view, &directory, port.parse()?, cx).await?;
        }
        project_results(&view, &directory, cx).await?;
        quick_open(&view, &directory, cx).await?;
        symbol_navigation(&view, &directory, cx).await?;
        batch_save_local(&view, &directory, cx).await?;
        word_completion(&view, &directory, cx).await?;
        snippet_library(&view, &directory, cx).await?;
        if std::env::var_os("ZED_IOS_SSH_TEST").is_some() {
            remote_replacement(&view, cx).await?;
        }
        background_find(&view, cx).await?;
        view.update_in(cx, |workspace, window, cx| -> Result<()> {
            workspace.present(Form::Project, window, cx);
            workspace
                .input
                .update(cx, |input, cx| input.set_text(project.name(), window, cx));
            workspace.apply(window, cx)?;
            ensure!(workspace.busy && !workspace.error && !workspace.notice.is_empty());
            Ok(())
        })??;
        wait_for_storage(&view, cx).await?;
        view.update_in(cx, |workspace, window, cx| -> Result<()> {
            ensure!(
                !workspace.busy && workspace.error && matches!(workspace.form, Some(Form::Project))
            );
            ensure!(workspace.input.read(cx).text(cx) == project.name());
            workspace.dismiss(window, cx);
            Ok(())
        })??;
        for (path, operation) in [
            ("new.rs", Operation::NewFile),
            ("new.rs", Operation::Read),
            ("copy.rs", Operation::Copy("fn main() {}".into())),
            ("rescue.rs", Operation::Copy("fn rescue() {}".into())),
        ] {
            if path == "rescue.rs" {
                std::fs::create_dir(directory.join("nested"))?;
                std::fs::write(directory.join("nested/note.txt"), "retained")?;
                std::fs::File::create_new(directory.join(".DS_Store"))?;
                for index in std::fs::read_dir(&directory)?.count()..storage::MAX_ENTRIES {
                    std::fs::File::create_new(directory.join(index.to_string()))?;
                }
                let entries = list_directory(&project, "", None)?;
                ensure!(entries.len() == storage::MAX_ENTRIES - 1);
                view.update(cx, |workspace, _| workspace.entries = entries)?;
            }
            view.update_in(cx, |workspace, window, cx| {
                workspace.execute(path.into(), operation, window, cx);
            })?;
            wait_for_storage(&view, cx).await?;
            view.update_in(cx, |workspace, window, cx| -> Result<()> {
                ensure!(!workspace.busy && workspace.tabs.len() == 1);
                ensure!(workspace.tabs[0].language_name().as_ref() == "Rust");
                if path == "rescue.rs" {
                    let tab = &workspace.tabs[workspace.active];
                    ensure!(tab.path == path && tab.base == "fn rescue() {}" && !tab.dirty);
                    ensure!(std::fs::read_to_string(directory.join(path))? == tab.base);
                    ensure!(workspace.entries.len() <= storage::MAX_ENTRIES);
                    ensure!(workspace.error && workspace.notice.contains("Copie enregistrée"));
                    ensure!(workspace.notice.contains(&storage::MAX_ENTRIES.to_string()));
                } else {
                    ensure!(!workspace.error);
                }
                workspace.close(0, window, cx);
                Ok(())
            })??;
        }
        view.update_in(cx, |workspace, window, cx| {
            workspace.settings.recent = Some((project.name().to_owned(), "rescue.rs".into()));
            workspace.settings.open_tabs = vec![
                "nested/note.txt".into(),
                "missing.txt".into(),
                "rescue.rs".into(),
            ];
            workspace.restore(window, cx);
        })?;
        wait_for_storage(&view, cx).await?;
        view.update_in(cx, |workspace, window, cx| -> Result<()> {
            ensure!(workspace.error && workspace.entries.is_empty());
            ensure!(workspace.notice.contains(&storage::MAX_ENTRIES.to_string()));
            ensure!(
                workspace.notice.contains("missing.txt") && workspace.skipped == ["missing.txt"]
            );
            ensure!(workspace.tabs.len() == 2 && workspace.active == 1);
            ensure!(workspace.tabs[0].editor.read(cx).text(cx) == "retained");
            let active = &workspace.tabs[workspace.active];
            ensure!(
                active.path == "rescue.rs" && active.editor.read(cx).text(cx) == "fn rescue() {}"
            );
            workspace.close(1, window, cx);
            workspace.close(0, window, cx);
            Ok(())
        })??;
        let paths: Vec<_> = (0..MAX_RESTORED_TABS)
            .map(|index| {
                let extension = if index == 0 { "rs" } else { "go" };
                format!("long-document-name-{index}.{extension}")
            })
            .collect();
        let session = Session {
            project,
            directory: String::new(),
            entries: Vec::new(),
            listing_error: None,
            documents: paths
                .iter()
                .map(|path| {
                    (
                        path.clone(),
                        PreparedText::new("// hello\r\n".into(), DocumentParent::Untracked),
                    )
                })
                .collect(),
            skipped: Vec::new(),
            active: paths[11].clone(),
        };
        view.update_in(cx, |workspace, window, cx| -> Result<()> {
            workspace.settings.open_tabs = paths.clone();
            // Only Rust is staged before the saved theme arrives. Later tabs must
            // not reload its grammar and accidentally repair its capture map.
            let saved = cx.theme().clone();
            let mut initial = (*saved).clone();
            initial.styles.syntax = Default::default();
            theme::GlobalTheme::update_theme(cx, initial.into());
            workspace.restore_session(session, window, cx);
            theme::GlobalTheme::update_theme(cx, saved);
            ensure!(workspace.busy && workspace.tabs.is_empty());
            Ok(())
        })??;
        wait_for_storage(&view, cx).await?;
        view.update(cx, |workspace, cx| -> Result<()> {
            ensure!(!workspace.busy && workspace.active == 11);
            ensure!(
                workspace.syntax_languages().count()
                    == 2 + usize::from(workspace.market.html.is_some())
                        + usize::from(workspace.market.toml.is_some())
            );
            ensure!(workspace.settings.open_tabs == paths && workspace.session_paths() == paths);
            let syntax = cx.theme().syntax();
            for (index, tab) in workspace.tabs.iter().enumerate() {
                ensure!(tab.language_name().as_ref() == if index == 0 { "Rust" } else { "Go" });
                ensure!(tab.editor.read(cx).text(cx) == "// hello\n");
                ensure!(tab.contents(false, cx)? == "// hello\r\n");
                let language = tab.language.as_ref().context("Missing restored language")?;
                ensure!(
                    language
                        .highlight_text("// hello", 0..8)
                        .any(|(_, id)| syntax.get_capture_name(id) == Some("comment")),
                    "Missing restored comment color for {}",
                    tab.path
                );
            }
            workspace.tabs[11].dirty = true;
            cx.notify();
            Ok(())
        })??;
        for _ in 0..200 {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(10))
                .await;
            if view.read_with(cx, |workspace, _| {
                let scroll = &workspace.tab_scroll;
                let Some(tab) = scroll.bounds_for_item(11) else {
                    return false;
                };
                let viewport = scroll.bounds();
                // Each measured child includes the close button or dirty dot.
                tab.right() > viewport.right()
                    && tab.left() + scroll.offset().x >= viewport.left() - px(1.)
                    && tab.right() + scroll.offset().x <= viewport.right() + px(1.)
            })? {
                return Ok(());
            }
        }
        anyhow::bail!("Active tab or dirty indicator outside the strip")
    }
    .await;
    std::fs::remove_dir_all(directory)?;
    result
}

async fn native_palette(
    view: &gpui::WeakEntity<Workspace>,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    use view::PanelAction;
    let original = "bravo\nalpha\nbravo";
    let (editor, commands) = view.update_in(cx, |workspace, window, cx| -> Result<_> {
        ensure!(workspace.tabs.is_empty());
        workspace.open_document("palette.txt".into(), original.into(), window, cx);
        window.request_virtual_keyboard();
        Ok((
            workspace.tabs[0].editor.clone(),
            EditorCommands::for_window(window).context("UIKit")?,
        ))
    })??;
    for (query, name, end, expected) in [
        (
            "editor: sort lines case sensitive",
            "SortLinesCaseSensitive",
            17,
            "alpha\nbravo\nbravo",
        ),
        ("MAJUSCULES", "ConvertToUpperCase", 5, "BRAVO\nalpha\nbravo"),
        (
            "editor::SelectAllMatches",
            "SelectAllMatches",
            5,
            "X\nalpha\nX",
        ),
    ] {
        view.update_in(cx, |workspace, window, cx| {
            workspace.focus(window, cx);
            editor.update(cx, |editor, cx| {
                editor.set_selected_text_range(0..end, window, cx)
            });
            window.request_virtual_keyboard();
            cx.notify();
        })?;
        for _ in 0..200 {
            if commands.responder_ready(editor.entity_id()) && commands.check_enabled(true).is_ok()
            {
                break;
            }
            cx.background_executor()
                .timer(std::time::Duration::from_millis(10))
                .await;
        }
        commands.send(Command::Palette)?;
        view.update_in(cx, |workspace, window, cx| -> Result<()> {
            ensure!(matches!(workspace.form, Some(Form::ActionFilter)));
            ensure!(workspace.input.focus_handle(cx).is_focused(window));
            let registered = workspace
                .palette_actions()
                .context("No focused editor palette")?;
            let mut ids = std::collections::BTreeSet::new();
            for (_, id) in view::COMMANDS
                .iter()
                .chain(palette::GROUPS.iter().flat_map(|(_, rows)| rows.iter()))
            {
                if !id.is_empty() {
                    ensure!(registered.contains_key(id), "Action missing from GPUI {id}");
                    ensure!(ids.insert(id), "Duplicate editor command {id}");
                }
            }
            ensure!(ids.len() == 126);
            ensure!(
                !workspace
                    .action_rows(cx)
                    .iter()
                    .any(|(_, a)| *a == PanelAction::Editor(name))
            );
            if name == "SortLinesCaseSensitive" {
                let section = PanelAction::Section("Opérations sur les lignes");
                workspace.command(section, window, cx);
                ensure!(
                    workspace
                        .action_rows(cx)
                        .iter()
                        .any(|(_, a)| *a == PanelAction::Editor(name))
                );
                workspace.command(section, window, cx);
                workspace
                    .input
                    .update(cx, |input, cx| input.set_text("cnvrttoupper", window, cx));
                let fuzzy = workspace.action_rows(cx);
                ensure!(
                    fuzzy
                        .first()
                        .is_some_and(|(_, a)| *a == PanelAction::Editor("ConvertToUpperCase")),
                    "Fuzzy command lookup"
                );
                workspace
                    .input
                    .update(cx, |input, cx| input.set_text("source control", window, cx));
                ensure!(
                    workspace
                        .action_rows(cx)
                        .iter()
                        .any(|(_, a)| *a == PanelAction::Navigate(Panel::Git)),
                    "Missing Git destination"
                );
            }
            workspace
                .input
                .update(cx, |input, cx| input.set_text(query, window, cx));
            Ok(())
        })??;
        // Wait for UIKit's text responder as well as removal of the editor
        // from the GPUI dispatch tree. Keyboard transitions can span frames.
        let filter = view.read_with(cx, |workspace, _| workspace.input.entity_id())?;
        for _ in 0..200 {
            if commands.responder_ready(filter)
                && view.update_in(cx, |_, window, cx| {
                    !editor.focus_handle(cx).is_rendered(window)
                })?
            {
                break;
            }
            cx.background_executor()
                .timer(std::time::Duration::from_millis(10))
                .await;
        }
        ensure!(
            commands.responder_ready(filter),
            "Palette responder missing for {query}"
        );
        view.update_in(cx, |workspace, window, cx| -> Result<()> {
            ensure!(!editor.focus_handle(cx).is_rendered(window));
            let rows = workspace.action_rows(cx);
            let matches: Vec<_> = rows
                .iter()
                .filter(|(_, action)| *action == PanelAction::Editor(name))
                .collect();
            ensure!(matches.len() == 1, "Missing or duplicate match {query}");
            ensure!(workspace.highlighted(&rows, cx) == Some(PanelAction::Editor(name)));
            Ok(())
        })??;
        if name == "SortLinesCaseSensitive" {
            if std::env::var_os("ZED_IOS_PALETTE_CAPTURE").is_some() {
                eprintln!("ZED_IOS_PALETTE_VISIBLE");
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(3))
                    .await;
            }
            commands.send(Command::Next)?;
            view.read_with(cx, |workspace, cx| -> Result<()> {
                ensure!(
                    workspace.highlighted(&workspace.action_rows(cx), cx)
                        == Some(PanelAction::Editor("SortLinesCaseInsensitive"))
                );
                Ok(())
            })??;
            commands.send(Command::Previous)?;
        }
        commands.send(Command::Confirm)?;
        ensure!(view.read_with(cx, |workspace, _| workspace.pending_command.is_some())?);
        for _ in 0..200 {
            if view.read_with(cx, |_, cx| {
                if name == "SelectAllMatches" {
                    editor.read(cx).selections.count() == 2
                } else {
                    editor.read(cx).text(cx) == expected
                }
            })? {
                break;
            }
            cx.background_executor()
                .timer(std::time::Duration::from_millis(10))
                .await;
        }
        view.update_in(cx, |workspace, window, cx| -> Result<()> {
            if name == "SelectAllMatches" {
                ensure!(editor.read(cx).selections.count() == 2);
                workspace.edit("X", window, cx);
            }
            ensure!(editor.read(cx).text(cx) == expected, "Result for {query}");
            workspace.edit("undo", window, cx);
            ensure!(editor.read(cx).text(cx) == original, "Undo {query}");
            Ok(())
        })??;
    }
    for _ in 0..200 {
        if commands.responder_ready(editor.entity_id()) && commands.check_enabled(true).is_ok() {
            break;
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(10))
            .await;
    }
    commands.send(Command::Palette)?;
    let filter = view.read_with(cx, |workspace, _| workspace.input.entity_id())?;
    for _ in 0..200 {
        if commands.responder_ready(filter) && commands.check_enabled(false).is_ok() {
            break;
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(10))
            .await;
    }
    commands.send(Command::Dismiss)?;
    view.update_in(cx, |workspace, window, cx| -> Result<()> {
        ensure!(
            workspace.form.is_none()
                && !workspace.compact_panel
                && editor.focus_handle(cx).is_focused(window)
        );
        ensure!(editor.read(cx).text(cx) == original);
        workspace.close(0, window, cx);
        if workspace.form.is_some() {
            workspace.discard(window, cx);
        }
        ensure!(workspace.tabs.is_empty());
        window.dismiss_virtual_keyboard();
        Ok(())
    })??;
    eprintln!(
        "ZED_IOS_PALETTE_OK 126 identifiers · fuzzy · UIKit · arrows · Return · Escape · groups · sort · uppercase · multi-cursor · undo"
    );
    Ok(())
}

thread_local! {
    static BLOCK_BUTTON: std::cell::Cell<Option<(bool, gpui::Point<gpui::Pixels>)>> = const { std::cell::Cell::new(None) };
}

thread_local! {
    static LOG_BUTTON:std::cell::Cell<Option<(bool,gpui::Point<gpui::Pixels>)>>=const{std::cell::Cell::new(None)};
}

thread_local! {
    static BLAME_POINT:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
}
thread_local! {
    static BRANCH_POINT:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
}
pub(super) fn locate_branch(d: gpui::Div, name: &str) -> gpui::Div {
    if (name == "main" && std::env::var_os("ZED_IOS_SMOKE").is_some()) || (name == "base" && git_tabs_smoke::active()) {
        d.on_children_prepainted(|bounds, _, _| {
            if let Some(b) = bounds.first() {
                BRANCH_POINT.set(Some(b.center()));
            }
        })
    } else {
        d
    }
}
pub(super) fn locate_blame(d: gpui::Div, row: u32) -> gpui::Div {
    if row == 0 && std::env::var_os("ZED_IOS_SMOKE").is_some() {
        d.on_children_prepainted(|bounds, _, _| {
            if let Some(b) = bounds.first() {
                BLAME_POINT.set(Some(b.center()));
            }
        })
    } else {
        d
    }
}

pub(super) fn locate_log(d: gpui::Div, detail: bool) -> gpui::Div {
    d.on_children_prepainted(move |bounds, _, _| {
        if let Some(b) = bounds.first() {
            assert!(b.size.height >= px(44.));
            LOG_BUTTON.set(Some((detail, b.center())));
        }
    })
}

pub(super) fn locate_block(controls: gpui::Div, staged: bool) -> gpui::Div {
    controls.on_children_prepainted(move |bounds, _, _| {
        if let Some(button) = bounds.last() {
            assert!(button.size.height >= px(44.) && button.size.width >= px(44.));
            BLOCK_BUTTON.set(Some((staged, button.center())));
        }
    })
}

async fn git_block_buttons(
    view: &gpui::WeakEntity<Workspace>,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    let name = format!("Atelier-{}", &uuid::Uuid::new_v4().to_string()[..6]);
    storage::new_project(&name)?;
    let directory = storage::projects().join(&name);
    let project = Project::local(name);
    let path = "settings.rs".to_owned();
    let file = directory.join(&path);
    let previous = view.read_with(cx, |workspace, _| workspace.project.clone())?;
    let result = async {
        let base = "const LIMIT: usize = 20;\n\nfn visible(count: usize) -> bool {\n    count < LIMIT\n}\n\nfn limit() -> usize {\n    LIMIT\n}\n\nconst THEME: &str = \"light\";\n";
        let work = base.replace("20;", "40;").replace("light","dark");
        std::fs::write(&file, base)?;
        let run = |command, revision| storage::git(&project, source_control::Request{command, revision});
        let start = run(GitCommand::Init, String::new())?;
        let saved = run(GitCommand::Stage(path.clone()), start.revision)?;
        run(GitCommand::Commit("Initial".into()), saved.revision)?;
        std::fs::write(&file, &work)?;
        let report = run(GitCommand::Status, String::new())?;
        view.update(cx, |workspace,cx| {
            workspace.project = Some(project.clone());
            workspace.panel = Panel::Git;
            workspace.sidebar = true;
            workspace.compact_panel = true;
            workspace.git_report = Some(report);
            cx.notify();
        })?;
        for staged in [false, true] {
            BLOCK_BUTTON.set(None);
            view.update(cx, |workspace,cx| workspace.run_git(GitCommand::Diff {path:path.clone(),staged},cx))?;
            wait_for_storage(view,cx).await?;
            for _ in 0..200 {
                if BLOCK_BUTTON.get().is_some_and(|(side,_)| side==staged) {break;}
                cx.background_executor().timer(std::time::Duration::from_millis(10)).await;
            }
            let (side,position)=BLOCK_BUTTON.get().context("Missing Git button")?;
            ensure!(staged == side);
            view.read_with(cx, |workspace,_|->Result<()> {
                let report = workspace.git_report.as_ref().context("Missing Git diff")?;
                let review = report.review.as_ref().context("Missing Git blocks")?;
                ensure!(review.blocks.len() == if staged {1} else {2});
                ensure!(review.blocks[0].text.contains("40;"));
                Ok(())
            })??;
            if !staged && std::env::var_os("ZED_IOS_BLOCK_CAPTURE").is_some() {
                eprintln!("ZED_IOS_BLOCK_VISIBLE");
                cx.background_executor().timer(std::time::Duration::from_secs(3)).await;
            }
            let (sent, received) = futures::channel::oneshot::channel();
            view.update_in(cx,|_,window,cx|{
                window.on_next_frame(move |window,cx| {
                    tap(position,window,cx);
                    assert!(sent.send(()).is_ok());
                });
                cx.notify();
            })?;
            received.await?;
            wait_for_storage(view,cx).await?;
            view.read_with(cx, |workspace,_|->Result<()> {
                let report = workspace.git_report.as_ref().context("Git button failed")?;
                ensure!(report.files.iter().any(|change|change.staged) != staged);
                if staged {
                    ensure!(report.diff.is_none());
                } else {
                    let remaining = report.review.as_ref().context("Lost Git review")?;
                    ensure!(remaining.blocks.len()==1 && remaining.blocks[0].text.contains("dark"));
                }
                Ok(())
            })??;
            ensure!(std::fs::read_to_string(&file)? == work);
        }
        index_buttons(view,&directory,&path,cx).await?;
        for (limit,subject) in [(25,"Préciser le seuil de visibilité"),(30,"Ajuster le seuil par défaut"),(40,"Adopter le thème sombre")]{
            let version=if limit==40{work.clone()}else{base.replace("20;",&format!("{limit};"))};
            std::fs::write(&file,version)?;
            let report=run(GitCommand::Status,String::new())?;
            let saved=run(GitCommand::Stage(path.clone()),report.revision)?;
            run(GitCommand::Commit(subject.into()),saved.revision)?;
        }
        let index=std::fs::read(directory.join(".git/index"))?;
        view.update(cx,|w,cx|{
            w.panel=Panel::Files;
            w.compact_panel=false;
            w.sidebar=false;
            cx.notify();
        })?;
        open_completion_file(view,&path,cx).await?;
        LOG_BUTTON.set(None);
        view.update_in(cx,|w,window,cx|->Result<()>{
            ensure!(w.accepts_editor_commands(window,cx),"FileHistory focus");
            window.dispatch_action(Box::new(git::FileHistory),cx);
            Ok(())
        })??;
        for detail in [false,true]{
            for _ in 0..700{
                if LOG_BUTTON.get().is_some_and(|(d,_)|d==detail){break;}
                cx.background_executor().timer(std::time::Duration::from_millis(10)).await;
            }
            let state=view.read_with(cx,|w,_|format!("panel={} sidebar={} compact={} busy={} log={} {} {}",w.panel==Panel::Git,w.sidebar,w.compact_panel,w.busy,w.git_report.as_ref().and_then(|r|r.log.as_ref()).is_some(),w.git_error,w.notice))?;
            let (stage,point)=LOG_BUTTON.get().with_context(||format!("Git history touch {detail}: {state}"))?;
            ensure!(detail==stage,"Missing detail {state}");
            view.read_with(cx,|w,_|->Result<()>{
                let page=w.git_report.as_ref().and_then(|r|r.log.as_ref()).context("Git history view")?;
                ensure!(page.query.path.as_deref()==Some(path.as_str())&&page.entries.len()==4);
                ensure!(page.detail.is_some()==detail);
                Ok(())
            })??;
            let (sent,received)=futures::channel::oneshot::channel();
            view.update_in(cx,|_,window,cx|{
                window.on_next_frame(move|window,cx|{
                    tap(point,window,cx);
                    assert!(sent.send(()).is_ok());
                });
                cx.notify();
            })?;
            received.await?;
            wait_for_storage(view,cx).await?;
        }
        view.read_with(cx,|w,_|->Result<()>{
            let diff=w.git_report.as_ref().and_then(|r|r.log.as_ref()).
                and_then(|p|p.detail.as_ref()).and_then(|d|d.patch.as_deref()).context("Diff tap")?;
            ensure!(diff.contains("-const LIMIT: usize = 30;")&&diff.contains("+const LIMIT: usize = 40;"));
            Ok(())
        })??;
        if std::env::var_os("ZED_IOS_LOG_CAPTURE").is_some(){
            eprintln!("ZED_IOS_LOG_DIFF_VISIBLE");
            cx.background_executor().timer(std::time::Duration::from_secs(3)).await;
        }
        git_documents_smoke::tap_open(view,true,cx).await?;
        view.update_in(cx,|w,window,cx|{
            for _ in 0..3{w.git_log_back(cx);}
            assert!(w.git_report.as_ref().is_some_and(|r|r.log.is_none()));
            w.open_git_history(false,window,cx);
        })?;
        wait_for_storage(view,cx).await?;
        view.read_with(cx,|w,_|->Result<()>{
            let page=w.git_report.as_ref().and_then(|r|r.log.as_ref()).context("Graph")?;
            ensure!(page.query.path.is_none()&&page.entries.len()==4&&page.entries[0].graph.is_some());
            Ok(())
        })??;
        if std::env::var_os("ZED_IOS_LOG_CAPTURE").is_some(){
            eprintln!("ZED_IOS_LOG_GRAPH_VISIBLE");
            cx.background_executor().timer(std::time::Duration::from_secs(3)).await;
        }
        view.update_in(cx,|w,window,cx|{
            w.present(Form::GitFilter,window,cx);
            w.input.update(cx,|e,cx|e.set_text("DUO seuil",window,cx));
            w.submit(window,cx);
        })?;
        wait_for_storage(view,cx).await?;
        view.update_in(cx,|w,window,cx|->Result<()>{
            let page=w.git_report.as_ref().and_then(|r|r.log.as_ref()).context("Search history")?;
            ensure!(page.query.filter=="DUO seuil" && page.entries.len()==2 && page.entries.iter().all(|e|e.subject.contains("seuil")));
            ensure!(w.tabs.len()==1 && w.tabs[0].editor.read(cx).text(cx)==work && !w.tabs[0].dirty);
            close_completion_file(w,window,cx)
        })??;
        blame_buttons(view,&path,cx).await?;
        ensure!(std::fs::read_to_string(&file)?==work && std::fs::read(directory.join(".git/index"))?==index);
        let status=run(GitCommand::Status,String::new())?;
        run(GitCommand::Branch("duo/theme".into()),status.revision)?;
        std::fs::write(&file,base)?;
        let status=run(GitCommand::Status,String::new())?;
        let staged=run(GitCommand::Stage(path.clone()),status.revision)?;
        run(GitCommand::Commit("Revenir au thème clair".into()),staged.revision)?;
        {
            let repo=git2::Repository::open(&directory)?;
            repo.remote("origin","/nonexistent/duo-remote")?;
            repo.reference("refs/remotes/origin/feature",repo.head()?.target().context("missing head")?,false,"test")?;
        }
        comparison_smoke::run(view,&directory,&path,cx).await?;
        branch_buttons(view,&path,&work,cx).await?;
        let expected=if smoke::sync_fixture()?.is_some(){"const LIMIT: usize = 55;\n"}else{&work};
        ensure!(std::fs::read_to_string(&file)?==expected);
        eprintln!("ZED_IOS_GIT_LOG_TOUCH_OK FileHistory · commit · diff · back · graph · search · index unchanged");
        Ok::<(),anyhow::Error>(())
    }.await;
    view.update(cx, |workspace, cx| {
        workspace.project = previous;
        workspace.git_report = None;
        workspace.panel = Panel::Files;
        workspace.compact_panel = false;
        workspace.notice.clear();
        cx.notify();
    })?;
    std::fs::remove_dir_all(directory)?;
    result?;
    eprintln!("ZED_IOS_GIT_TOUCH_OK stage · unstage · worktree unchanged");
    Ok(())
}

thread_local! {
    static AGENT_BUTTONS: std::cell::Cell<[Option<gpui::Point<gpui::Pixels>>;2]> = const { std::cell::Cell::new([None;2]) };
}

pub(super) fn locate_agent(controls: gpui::Div, apply: bool) -> gpui::Div {
    controls.on_children_prepainted(move |bounds, _, _| {
        if apply {
            review_smoke::MENU.set(bounds.first().map(|b| b.center()));
        }
        if let Some(button) = bounds.last() {
            assert!(button.size.height >= px(44.) && button.size.width >= px(44.));
            let mut buttons = AGENT_BUTTONS.get();
            buttons[usize::from(apply)] = Some(button.center());
            AGENT_BUTTONS.set(buttons);
        }
    })
}

async fn agent_buttons(
    view: &gpui::WeakEntity<Workspace>,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    AGENT_BUTTONS.set([None; 2]);
    view.update_in(cx, agent::preview_fixture)??;
    for index in 0..2 {
        for _ in 0..200 {
            if AGENT_BUTTONS.get()[index].is_some() {
                break;
            }
            cx.background_executor()
                .timer(std::time::Duration::from_millis(10))
                .await;
        }
        let position = AGENT_BUTTONS.get()[index].context("Missing agent control")?;
        if index == 1 {
            view.read_with(cx, |workspace, _| -> Result<()> {
                let change = workspace.tabs[1]
                    .thread
                    .proposal
                    .as_ref()
                    .context("Missing agent review")?;
                ensure!(change.review.counts() == (1, 2));
                Ok(())
            })??;
            if std::env::var_os("ZED_IOS_AGENT_CAPTURE").is_some() {
                eprintln!("ZED_IOS_AGENT_VISIBLE");
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(3))
                    .await;
            }
        }
        let (sent, received) = futures::channel::oneshot::channel();
        view.update_in(cx, |_, window, cx| {
            window.on_next_frame(move |window, cx| {
                tap(position, window, cx);
                assert!(sent.send(()).is_ok());
            });
            cx.notify();
        })?;
        received.await?;
    }
    view.update_in(cx, |workspace, window, cx| -> Result<()> {
        ensure!(workspace.tabs[1].thread.proposal.is_none());
        ensure!(workspace.tabs[1].editor.read(cx).text(cx) == "const LIMIT: usize = 20;\n");
        let theme = workspace.tabs[0].editor.clone();
        ensure!(theme.read(cx).text(cx) == "const MODE: &str = \"dark\";\n");
        theme.update(cx, |editor, cx| editor.undo(&Undo, window, cx));
        ensure!(theme.read(cx).text(cx) == "const MODE: &str = \"light\";\n");
        workspace.tabs.clear();
        workspace.active = 0;
        workspace.panel = Panel::Files;
        workspace.compact_panel = false;
        workspace.notice.clear();
        cx.notify();
        Ok(())
    })??;
    eprintln!("ZED_IOS_AGENT_TOUCH_OK");
    Ok(())
}

thread_local! {
    static SEARCH_HIT:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
}
pub(super) fn locate_hit(controls: gpui::Div) -> gpui::Div {
    controls.on_children_prepainted(|bounds, _, _| {
        if let Some(button) = bounds.first() {
            assert!(button.size.height >= px(44.));
            SEARCH_HIT.set(Some(button.center()));
        }
    })
}

async fn project_results(
    view: &gpui::WeakEntity<Workspace>,
    directory: &std::path::Path,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    let source = directory.join("sources");
    std::fs::create_dir(&source)?;
    std::fs::write(source.join(".gitignore"), "generated.rs\n")?;
    std::fs::write(source.join("generated.rs"), "// café\n")?;
    std::fs::write(source.join("app.rs"), "// 🦀\r\nfn café() {}\r\n")?;
    std::fs::write(source.join("menu.rs"), "// carte\n")?;
    std::fs::write(source.join("notes.txt"), "café")?;
    let (editor, commands) = view.update_in(cx, |workspace, window, cx| -> Result<_> {
        ensure!(workspace.tabs.is_empty());
        workspace.open_document("sources/menu.rs".into(), "// carte\n".into(), window, cx);
        let editor = workspace.tabs[0].editor.clone();
        editor.update(cx, |editor, cx| {
            editor.set_selected_text_range(0..0, window, cx);
            editor.replace_text_in_range(None, "// CAFÉ du jour\n", window, cx);
        });
        window.request_virtual_keyboard();
        Ok((editor, EditorCommands::for_window(window).context("UIKit")?))
    })??;
    for _ in 0..200 {
        if commands.responder_ready(editor.entity_id()) && commands.check_enabled(true).is_ok() {
            break;
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(10))
            .await;
    }
    SEARCH_HIT.set(None);
    commands.send(Command::FindProject)?;
    view.update_in(cx, |workspace, window, cx| -> Result<()> {
        ensure!(matches!(workspace.form, Some(Form::ProjectFind(_))));
        workspace.project_find.query.filters = "sources/*.rs".into();
        workspace
            .input
            .update(cx, |input, cx| input.set_text("café", window, cx));
        workspace.apply(window, cx)?;
        ensure!(workspace.project_find.pending.is_some());
        // Supersede a running search before its callback can paint.
        workspace.project_find.query.word = true;
        workspace.run_project_find(cx);
        Ok(())
    })??;
    for _ in 0..250 {
        if SEARCH_HIT.get().is_some() {
            break;
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(10))
            .await;
    }
    view.read_with(cx, |workspace, _| -> Result<()> {
        let state = &workspace.project_find;
        let result = state
            .result
            .as_ref()
            .with_context(|| format!("Recherche absente {}", state.error))?;
        ensure!(
            result.hits.len() == 2
                && result.hits[0].path == "sources/app.rs"
                && result.hits[1].preview.contains("CAFÉ"),
            "Résultats incohérents {} / {}",
            result.hits.len(),
            result.scanned
        );
        Ok(())
    })??;
    let position = SEARCH_HIT.get().context("Missing project result")?;
    if std::env::var_os("ZED_IOS_SEARCH_CAPTURE").is_some() {
        eprintln!("ZED_IOS_SEARCH_VISIBLE");
        cx.background_executor()
            .timer(std::time::Duration::from_secs(3))
            .await;
    }
    let (sent, received) = futures::channel::oneshot::channel();
    view.update_in(cx, |_, window, cx| {
        window.on_next_frame(move |window, cx| {
            tap(position, window, cx);
            assert!(sent.send(()).is_ok());
        });
        cx.notify();
    })?;
    received.await?;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |workspace, window, cx| -> Result<()> {
        let current = workspace
            .tabs
            .get(workspace.active)
            .context("Onglet absent")?;
        ensure!(current.path == "sources/app.rs" && !workspace.compact_panel);
        let selection = current.editor.update(cx, |editor, cx| {
            editor.selected_text_range(false, window, cx)
        });
        ensure!(
            selection.map(|s| s.range) == Some(9..13),
            "Unexpected UTF-16 selection"
        );
        let generation = workspace.project_find.generation;
        workspace.open_hit(generation, 1, window, cx);
        ensure!(workspace.active == 0 && !workspace.error);
        editor.update(cx, |editor, cx| {
            editor.replace_text_in_range(None, "thé", window, cx)
        });
        workspace.open_hit(generation, 1, window, cx);
        ensure!(workspace.error && workspace.notice.contains("périmé"));
        ensure!(editor.read(cx).text(cx).contains("thé du jour"));
        workspace.project_find = Default::default();
        workspace.tabs.clear();
        workspace.active = 0;
        workspace.panel = Panel::Files;
        workspace.error = false;
        workspace.notice.clear();
        window.dismiss_virtual_keyboard();
        cx.notify();
        Ok(())
    })??;
    replace_three(view, &source, cx).await?;
    std::fs::remove_dir_all(source)?;
    eprintln!("ZED_IOS_PROJECT_TOUCH_OK UIKit · UTF-16 · CRLF · draft · ignore · stale");
    Ok(())
}

thread_local! {
    static REPLACE_BUTTON:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
}
pub(super) fn locate_replacement(controls: gpui::Div) -> gpui::Div {
    controls.on_children_prepainted(|bounds, _, _| {
        if let Some(button) = bounds.get(1) {
            assert!(button.size.height >= px(44.));
            REPLACE_BUTTON.set(Some(button.center()));
        }
    })
}

async fn wait_project_search(
    view: &gpui::WeakEntity<Workspace>,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    for _ in 0..1000 {
        if view.read_with(cx, |w, _| w.project_find.pending.is_none())? {
            return Ok(());
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(10))
            .await;
    }
    anyhow::bail!("Délai de recherche dépassé")
}

async fn replace_three(
    view: &gpui::WeakEntity<Workspace>,
    source: &std::path::Path,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    let last = source.join("price.rs");
    std::fs::write(&last, "// café\n")?;
    let draft = "// Café et café\n";
    REPLACE_BUTTON.set(None);
    let (commands, editor_id) = view.update_in(cx, |workspace, window, cx| -> Result<_> {
        workspace.open_document("sources/menu.rs".into(), draft.into(), window, cx);
        window.request_virtual_keyboard();
        Ok((
            EditorCommands::for_window(window).context("No UIKit")?,
            workspace.tabs[0].editor.entity_id(),
        ))
    })??;
    wait_responder(&commands, editor_id, true, cx).await?;
    commands.send(Command::ReplaceProject)?;
    view.update_in(cx, |workspace, window, cx| -> Result<()> {
        ensure!(
            matches!(&workspace.form,Some(Form::ProjectFind(action)) if action.replace_enabled)
        );
        workspace.project_find.query.filters = "sources/*.rs".into();
        workspace
            .input
            .update(cx, |edit, cx| edit.set_text("café", window, cx));
        workspace.submit_return(window, cx);
        ensure!(matches!(workspace.form, Some(Form::ProjectReplace)));
        workspace
            .input
            .update(cx, |edit, cx| edit.set_text("thé", window, cx));
        workspace.apply(window, cx)
    })??;
    wait_project_search(view, cx).await?;
    std::fs::write(&last, "// concurrent\n")?;
    view.update_in(cx, |workspace, window, cx| -> Result<()> {
        let state = &mut workspace.project_find;
        let result = state
            .result
            .as_mut()
            .context("Missing replacement preview")?;
        ensure!(result.hits.len() == 4);
        result.hits[2]
            .edit
            .as_mut()
            .context("Missing edit")?
            .selected = false;
        let generation = state.generation;
        workspace.replace_selected(generation, window, cx)
    })??;
    wait_project_search(view, cx).await?;
    view.read_with(cx, |workspace, cx| -> Result<()> {
        ensure!(
            workspace.error && workspace.notice.contains("price.rs"),
            "{}",
            workspace.notice
        );
        ensure!(workspace.tabs.len() == 1 && workspace.tabs[0].editor.read(cx).text(cx) == draft);
        Ok(())
    })??;
    std::fs::write(&last, "// café\n")?;
    REPLACE_BUTTON.set(None);
    view.update(cx, |workspace, cx| {
        workspace.notice.clear();
        workspace.error = false;
        cx.notify();
    })?;
    for _ in 0..200 {
        if REPLACE_BUTTON.get().is_some() {
            break;
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(10))
            .await;
    }
    let position = REPLACE_BUTTON.get().context("Missing replace button")?;
    if std::env::var_os("ZED_IOS_REPLACE_CAPTURE").is_some() {
        eprintln!("ZED_IOS_REPLACE_VISIBLE");
        cx.background_executor()
            .timer(std::time::Duration::from_secs(3))
            .await;
    }
    let (sent, received) = futures::channel::oneshot::channel();
    view.update_in(cx, |_, window, cx| {
        window.on_next_frame(move |window, cx| {
            tap(position, window, cx);
            assert!(sent.send(()).is_ok());
        });
        cx.notify();
    })?;
    received.await?;
    wait_project_search(view, cx).await?;
    view.update_in(cx, |workspace, window, cx| -> Result<()> {
        ensure!(
            workspace.tabs.len() == 3 && !workspace.error,
            "{}",
            workspace.notice
        );
        for tab in &workspace.tabs {
            let (before, after) = match tab.path.as_str() {
                "sources/menu.rs" => (draft, "// thé et café\n"),
                "sources/price.rs" => ("// café\n", "// thé\n"),
                "sources/app.rs" => ("// 🦀\nfn café() {}\n", "// 🦀\nfn thé() {}\n"),
                _ => anyhow::bail!("Unexpected target"),
            };
            ensure!(
                tab.editor.read(cx).text(cx) == after && tab.dirty,
                "{}",
                tab.path
            );
            tab.editor
                .update(cx, |editor, cx| editor.undo(&Undo, window, cx));
            ensure!(tab.editor.read(cx).text(cx) == before);
        }
        workspace.tabs.clear();
        workspace.active = 0;
        workspace.project_find = Default::default();
        workspace.panel = Panel::Files;
        workspace.compact_panel = false;
        workspace.notice.clear();
        window.dismiss_virtual_keyboard();
        cx.notify();
        Ok(())
    })??;
    ensure!(std::fs::read_to_string(last)? == "// café\n");
    ensure!(std::fs::read_to_string(source.join("app.rs"))? == "// 🦀\r\nfn café() {}\r\n");
    ensure!(std::fs::read_to_string(source.join("menu.rs"))? == "// carte\n");
    eprintln!(
        "ZED_IOS_PROJECT_REPLACE_OK UIKit · three files · conflict · selection · undo · disk unchanged"
    );
    Ok(())
}

async fn remote_replacement(
    view: &gpui::WeakEntity<Workspace>,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    let pair = storage::paired().context("Missing QA Mac")?;
    let project = Project::Server(pair.server);
    let prefix = format!("replace-{}", uuid::Uuid::new_v4());
    let files = [format!("{prefix}-a.rs"), format!("{prefix}-b.rs")];
    let executor = cx.background_executor().clone();
    let request = async |index: usize, op: Operation| -> Result<Reply> {
        let project = project.clone();
        let path = files[index].clone();
        let pin = pair.pin.clone();
        executor
            .spawn(async move { storage::perform(&project, &path, &op, Some(pin)) })
            .await
    };
    let initial = "// 🦀\r\nfn café() {}\r\n";
    for index in 0..2 {
        ensure!(matches!(
            request(index, Operation::Copy(initial.into())).await?,
            Reply::Created(_)
        ));
    }
    let previous = view.update_in(cx, |workspace, window, cx| -> Result<_> {
        ensure!(workspace.tabs.is_empty());
        let previous = workspace.project.clone().context("Local fixture")?;
        workspace.settings = WorkspaceSettings::load()?;
        workspace.open_project(project.clone(), window, cx);
        Ok(previous)
    })??;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |workspace, window, cx| -> Result<()> {
        ensure!(
            workspace.project.as_ref() == Some(&project),
            "Open SSH: {}",
            workspace.notice
        );
        workspace.open_finder(&Default::default(), window, cx);
        workspace
            .input
            .update(cx, |input, cx| input.set_text(files[0].clone(), window, cx));
        Ok(())
    })??;
    wait_finder(view, cx, &files[0]).await?;
    view.update_in(cx, |workspace, window, cx| -> Result<()> {
        ensure!(
            workspace.finder.rows.first() == Some(&files[0]),
            "Missing SSH path {}",
            workspace.finder.message
        );
        workspace.submit_return(window, cx);
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |workspace, window, cx| -> Result<()> {
        let tab = workspace.tabs.first().context("SSH document")?;
        ensure!(tab.path == files[0]);
        tab.editor.update(cx, |editor, cx| {
            editor.set_selected_text_range(0..0, window, cx);
            editor.replace_text_in_range(None, "// brouillon\n", window, cx);
        });
        workspace.project_find.query = crate::project_search::Query {
            text: r"(caf)é".into(),
            regex: true,
            filters: format!("{prefix}-*.rs"),
            replacement: Some("${1}etière".into()),
            ..Default::default()
        };
        workspace.run_project_find(cx);
        Ok(())
    })??;
    wait_project_search(view, cx).await?;
    view.update_in(cx, |workspace, window, cx| -> Result<()> {
        let state = &workspace.project_find;
        let result = state
            .result
            .as_ref()
            .with_context(|| format!("SSH search: {}", state.error))?;
        ensure!(result.hits.len() == 2 && result.hits[0].line == 3 && result.hits[1].line == 2);
        workspace.replace_selected(state.generation, window, cx)
    })??;
    wait_project_search(view, cx).await?;
    view.read_with(cx,|workspace,cx|->Result<()>{
        ensure!(workspace.tabs.len()==2 && workspace.tabs.iter().all(|tab|tab.dirty && tab.editor.read(cx).text(cx).contains("fn cafetière()")),"SSH replacement: {}",workspace.notice);
        Ok(())
    })??;
    for index in 0..2 {
        ensure!(
            matches!(request(index,Operation::Read).await?,Reply::Document(text,..) if text==initial)
        );
        view.update_in(cx, |workspace, window, cx| {
            workspace.activate(index, window, cx);
            workspace.save(window, cx);
        })?;
        wait_for_storage(view, cx).await?;
        view.read_with(cx, |workspace, _| -> Result<()> {
            ensure!(
                !workspace.tabs[index].dirty && !workspace.error,
                "SSH save: {}",
                workspace.notice
            );
            Ok(())
        })??;
        let expected = format!(
            "{}// 🦀\r\nfn cafetière() {{}}\r\n",
            if index == 0 { "// brouillon\r\n" } else { "" }
        );
        ensure!(
            matches!(request(index,Operation::Read).await?,Reply::Document(text,..) if text==expected)
        );
    }
    view.update_in(cx, |workspace, window, cx| {
        workspace.close(1, window, cx);
        workspace.open_symbols(true, window, cx);
        workspace
            .input
            .update(cx, |field, cx| field.set_text("cafetière", window, cx));
    })?;
    wait_symbols(view, cx, "cafetière").await?;
    view.update_in(cx, |workspace, window, cx| -> Result<()> {
        let state = workspace.symbols.as_ref().context("SSH symbols")?;
        for (i, path) in files.iter().enumerate() {
            ensure!(
                state
                    .rows
                    .iter()
                    .any(|r| r.path.as_ref() == path && r.line == 3 - i as u32),
                "Missing SSH symbol {path} {}",
                state.message
            );
        }
        workspace.dismiss(window, cx);
        workspace.close(0, window, cx);
        Ok(())
    })??;
    semantic_navigation(view, cx).await?;
    view.update_in(cx, |workspace, window, cx| -> Result<()> {
        workspace.settings = WorkspaceSettings::default();
        workspace.open_project(previous, window, cx);
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    view.read_with(cx, |workspace, _| -> Result<()> {
        ensure!(matches!(workspace.project, Some(Project::Local(_))) && workspace.tabs.is_empty());
        Ok(())
    })??;
    eprintln!("ZED_IOS_SYMBOLS_SSH_OK SFTP · UTF-8 · CRLF");
    eprintln!("ZED_IOS_FINDER_SSH_OK");
    eprintln!(
        "ZED_IOS_PROJECT_REPLACE_SSH_OK open draft · closed file · regex · explicit saves · CRLF"
    );
    Ok(())
}

async fn wait_finder(
    view: &gpui::WeakEntity<Workspace>,
    cx: &mut gpui::AsyncWindowContext,
    query: &str,
) -> Result<()> {
    for _ in 0..400 {
        if view.read_with(cx, |workspace, cx| {
            matches!(workspace.form, Some(Form::QuickOpen))
                && !workspace.finder.pending()
                && workspace.finder.ready_for(query)
                && workspace.input.read(cx).text(cx) == query
        })? {
            return Ok(());
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(10))
            .await;
    }
    anyhow::bail!("Picker did not finish")
}

pub(super) async fn wait_responder(
    commands: &EditorCommands,
    target: gpui::EntityId,
    editor: bool,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    for _ in 0..250 {
        if commands.responder_ready(target) && commands.check_enabled(editor).is_ok() {
            return Ok(());
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(10))
            .await;
    }
    commands.check_enabled(editor)?;
    anyhow::bail!("Keyboard target {target:?} not ready (editor={editor})")
}

async fn quick_open(
    view: &gpui::WeakEntity<Workspace>,
    directory: &std::path::Path,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    let source = directory.join("app");
    let original = "export {}\n🦀 café\nconst name = 'Duo'\n";
    for folder in ["api", "components", "tests", "generated"] {
        std::fs::create_dir_all(source.join(folder))?;
        std::fs::write(source.join(folder).join("RequestBuilder.ts"), original)?;
    }
    std::fs::write(source.join(".ignore"), "generated/\n")?;
    std::fs::write(source.join("api/RequestBody.ts"), original)?;
    std::fs::write(source.join("tests/RequestBuilder.test.ts"), original)?;
    let (editor, commands) = view.update_in(cx, |workspace, window, cx| -> Result<_> {
        ensure!(workspace.tabs.is_empty());
        workspace.open_document("app/api/RequestBody.ts".into(), original.into(), window, cx);
        window.request_virtual_keyboard();
        Ok((
            workspace.tabs[0].editor.clone(),
            EditorCommands::for_window(window).context("No UIKit")?,
        ))
    })??;
    wait_responder(&commands, editor.entity_id(), true, cx).await?;
    commands.send(Command::QuickOpen)?;
    let filter = view.update_in(cx, |workspace, window, cx| -> Result<_> {
        ensure!(matches!(workspace.form, Some(Form::QuickOpen)));
        workspace
            .input
            .update(cx, |input, cx| input.set_text("reqb", window, cx));
        Ok(workspace.input.entity_id())
    })??;
    wait_finder(view, cx, "reqb").await?;
    wait_responder(&commands, filter, false, cx).await?;
    view.read_with(cx, |workspace, _| -> Result<()> {
        let rows = &workspace.finder.rows;
        ensure!(
            rows.len() == 5 && !rows.iter().any(|s| s.contains("generated/")),
            "Finder: {rows:?} {}",
            workspace.finder.message
        );
        Ok(())
    })??;
    commands.send(Command::Next)?;
    ensure!(view.read_with(cx, |w, _| w.finder.selected == 1)?);
    if std::env::var_os("ZED_IOS_FINDER_CAPTURE").is_some() {
        eprintln!("ZED_IOS_FINDER_VISIBLE");
        cx.background_executor()
            .timer(std::time::Duration::from_secs(3))
            .await;
    }
    commands.send(Command::Previous)?;
    ensure!(view.read_with(cx, |w, _| w.finder.selected == 0)?);
    commands.send(Command::Dismiss)?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(w.form.is_none() && w.tabs.len() == 1 && !w.compact_panel);
        window.request_virtual_keyboard();
        cx.notify();
        Ok(())
    })??;
    wait_responder(&commands, editor.entity_id(), true, cx).await?;
    commands.send(Command::QuickOpen)?;
    let query = "components/reqb:2:3";
    let filter = view.update_in(cx, |w, window, cx| {
        w.input
            .update(cx, |input, cx| input.set_text(query, window, cx));
        w.input.entity_id()
    })?;
    wait_finder(view, cx, query).await?;
    wait_responder(&commands, filter, false, cx).await?;
    commands.send(Command::Confirm)?;
    wait_for_storage(view, cx).await?;
    let target = view.update_in(cx, |w, window, cx| -> Result<_> {
        let tab = w.tabs.get(w.active).context("File not opened")?;
        ensure!(
            tab.path == "app/components/RequestBuilder.ts",
            "Selected {}",
            tab.path
        );
        let selected = tab.editor.update(cx, |editor, cx| {
            editor.selected_text_range(false, window, cx)
        });
        ensure!(
            selected.map(|s| s.range) == Some(13..13),
            "Unexpected column after emoji"
        );
        window.request_virtual_keyboard();
        Ok(tab.editor.clone())
    })??;
    for (input, position) in [("+1", 18), ("1:3", 2), ("3", 18), ("b2", 0)] {
        wait_responder(&commands, target.entity_id(), true, cx).await?;
        commands.send(Command::GoToLine)?;
        view.update_in(cx, |w, window, cx| -> Result<()> {
            ensure!(matches!(w.form, Some(Form::GoToLine)));
            w.input
                .update(cx, |field, cx| field.set_text(input, window, cx));
            w.apply(window, cx)?;
            let selection = target
                .update(cx, |editor, cx| {
                    editor.selected_text_range(false, window, cx)
                })
                .context("No caret")?
                .range;
            ensure!(
                selection == (position..position),
                "Go to {input}: {selection:?}"
            );
            window.request_virtual_keyboard();
            cx.notify();
            Ok(())
        })??;
    }
    let range = "app/components/RequestBuilder.ts:1-2";
    view.update_in(cx, |w, window, cx| {
        w.open_finder(&Default::default(), window, cx);
        w.input
            .update(cx, |input, cx| input.set_text(range, window, cx));
    })?;
    wait_finder(view, cx, range).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        w.submit_return(window, cx);
        ensure!(w.form.is_none() && w.tabs.len() == 2 && target == w.tabs[w.active].editor);
        let selection = target
            .update(cx, |editor, cx| {
                editor.selected_text_range(false, window, cx)
            })
            .context("No selection")?
            .range;
        ensure!(selection == (0..18), "Selected {selection:?}");
        ensure!(target.read(cx).text(cx) == original);
        w.history = Default::default();
        target.update(cx, |field, cx| {
            field.set_selected_text_range(13..17, window, cx)
        });
        w.activate(0, window, cx);
        target.update(cx, |field, cx| {
            field.replace_text_in_range(Some(0..0), "// ", window, cx)
        });
        window.request_virtual_keyboard();
        cx.notify();
        Ok(())
    })??;
    wait_responder(&commands, editor.entity_id(), true, cx).await?;
    commands.send(Command::Back)?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(w.active == 1 && w.history.available(false));
        target.update(cx, |field, cx| -> Result<()> {
            let range = field
                .selected_text_range(false, window, cx)
                .context("No historical selection")?
                .range;
            ensure!(range == (16..20), "Shifted range {range:?}");
            field.undo(&Undo, window, cx);
            ensure!(field.text(cx) == original);
            field.set_selected_text_range(13..17, window, cx);
            Ok(())
        })?;
        window.request_virtual_keyboard();
        cx.notify();
        Ok(())
    })??;
    wait_responder(&commands, target.entity_id(), true, cx).await?;
    commands.send(Command::Forward)?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(w.active == 0 && w.history.available(true));
        w.close(1, window, cx);
        ensure!(w.tabs.len() == 1);
        w.navigate_history(true, window, cx);
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(w.active == 1 && w.tabs.len() == 2);
        let reopened = &w.tabs[1].editor;
        ensure!(reopened != &target);
        let range = reopened
            .update(cx, |field, cx| field.selected_text_range(false, window, cx))
            .context("Reopened selection")?
            .range;
        ensure!(range == (13..17), "Reopened {range:?}");
        eprintln!("ZED_IOS_HISTORY_OK UIKit · back · forward · anchor · reopen");
        w.close(1, window, cx);
        w.open_finder(
            &workspace::ToggleFileFinder {
                include_ignored: Some(true),
                separate_history: true,
            },
            window,
            cx,
        );
        Ok(())
    })??;
    wait_finder(view, cx, "").await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(
            w.finder
                .rows
                .first()
                .is_some_and(|s| s == "app/components/RequestBuilder.ts")
        );
        ensure!(
            w.finder
                .rows
                .iter()
                .any(|s| s == "app/generated/RequestBuilder.ts")
        );
        w.dismiss(window, cx);
        w.close(0, window, cx);
        ensure!(w.tabs.is_empty());
        window.dismiss_virtual_keyboard();
        Ok(())
    })??;
    std::fs::remove_dir_all(source)?;
    eprintln!("ZED_IOS_FINDER_OK UIKit · filters · history · UTF-16 · absolute · relative · range");
    Ok(())
}

async fn wait_symbols(
    view: &gpui::WeakEntity<Workspace>,
    cx: &mut gpui::AsyncWindowContext,
    query: &str,
) -> Result<()> {
    for _ in 0..1800 {
        if view.read_with(cx, |w, _| {
            w.symbols
                .as_ref()
                .is_some_and(|s| !s.pending && (s.input == query || !s.message.is_empty()))
        })? {
            return Ok(());
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(10))
            .await;
    }
    anyhow::bail!("Timeout resolving symbols")
}

async fn symbol_navigation(
    view: &gpui::WeakEntity<Workspace>,
    directory: &std::path::Path,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    let source = directory.join("src");
    std::fs::create_dir_all(&source)?;
    let base = "// 🦀 Démonstration\npub struct Cache;\n";
    let draft =
        "\nimpl Cache {\n    fn charger(&self) {}\n    fn vider(&self) {}\n}\n\nfn main() {}\n";
    let python = "# 🌍\nclass Client:\n    def request_sync(self):\n        pass\n";
    std::fs::write(source.join("cache.rs"), base)?;
    std::fs::write(source.join("client.py"), python)?;
    std::fs::write(source.join("ignored.py"), python)?;
    std::fs::write(source.join(".ignore"), "ignored.py\n")?;
    let (editor, commands) = view.update_in(cx, |w, window, cx| -> Result<_> {
        ensure!(w.tabs.is_empty());
        w.open_document("src/cache.rs".into(), base.into(), window, cx);
        let editor = w.tabs[0].editor.clone();
        editor.update(cx, |editor, cx| {
            let end = base.encode_utf16().count();
            editor.set_selected_text_range(end..end, window, cx);
            editor.replace_text_in_range(None, draft, window, cx);
        });
        window.request_virtual_keyboard();
        Ok((editor, EditorCommands::for_window(window).context("UIKit")?))
    })??;
    wait_responder(&commands, editor.entity_id(), true, cx).await?;
    commands.send(Command::Outline)?;
    wait_symbols(view, cx, "").await?;
    let filter = view.read_with(cx, |w, _| -> Result<_> {
        let s = w.symbols.as_ref().context("Plan")?;
        ensure!(
            s.rows.len() == 5
                && s.rows[2].line == 5
                && s.rows[2].depth == 1
                && s.rows[2].label.contains("charger"),
            "Plan {:?} {}",
            s.rows.iter().map(|r| &r.label).collect::<Vec<_>>(),
            s.message
        );
        Ok(w.input.entity_id())
    })??;
    wait_responder(&commands, filter, false, cx).await?;
    if std::env::var_os("ZED_IOS_SYMBOLS_CAPTURE").is_some() {
        eprintln!("ZED_IOS_SYMBOLS_VISIBLE");
        cx.background_executor()
            .timer(std::time::Duration::from_secs(3))
            .await;
    }
    view.update_in(cx, |w, window, cx| {
        w.input
            .update(cx, |field, cx| field.set_text("Cache chrg", window, cx))
    })?;
    wait_symbols(view, cx, "Cache chrg").await?;
    view.read_with(cx, |w, _| -> Result<()> {
        let s = w.symbols.as_ref().context("Plan filtré")?;
        ensure!(
            s.rows.len() == 2 && s.rows[0].ancestor && s.selected == 1,
            "Filtre {:?}",
            s.rows.iter().map(|r| &r.label).collect::<Vec<_>>()
        );
        Ok(())
    })??;
    commands.send(Command::Confirm)?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let pos = editor
            .update(cx, |editor, cx| {
                editor.selected_text_range(false, window, cx)
            })
            .context("Sélection")?
            .range;
        let content = editor.read(cx).text(cx);
        let (prefix, _) = content.split_once("fn charger").context("Rust method")?;
        let target = prefix.encode_utf16().count();
        ensure!(
            w.form.is_none() && w.tabs[0].dirty && pos == (target..target),
            "Plan {pos:?} target {target} {content:?} {}",
            w.notice
        );
        window.request_virtual_keyboard();
        Ok(())
    })??;
    wait_responder(&commands, editor.entity_id(), true, cx).await?;
    SEARCH_HIT.set(None);
    commands.send(Command::ProjectSymbols)?;
    wait_symbols(view, cx, "").await?;
    let filter = view.update_in(cx, |w, window, cx| -> Result<_> {
        let s = w.symbols.as_ref().context("Index")?;
        ensure!(
            s.project
                && s.rows
                    .iter()
                    .any(|r| r.path.as_ref() == "src/cache.rs" && r.label.contains("charger")),
            "Missing draft {}",
            s.message
        );
        w.input
            .update(cx, |field, cx| field.set_text("reqsync", window, cx));
        Ok(w.input.entity_id())
    })??;
    wait_symbols(view, cx, "reqsync").await?;
    wait_responder(&commands, filter, false, cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        let s = w.symbols.as_ref().context("Symboles")?;
        ensure!(
            s.rows.len() == 2
                && s.rows[s.selected].path.as_ref() == "src/client.py"
                && s.rows[s.selected].line == 3,
            "Symboles {:?}",
            s.rows.iter().map(|r| &r.label).collect::<Vec<_>>()
        );
        Ok(())
    })??;
    for _ in 0..200 {
        if SEARCH_HIT.get().is_some() {
            break;
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(10))
            .await;
    }
    let position = SEARCH_HIT
        .get()
        .context("Missing selected project symbol")?;
    let (sent, received) = futures::channel::oneshot::channel();
    view.update_in(cx, |_, window, cx| {
        window.on_next_frame(move |window, cx| {
            tap(position, window, cx);
            assert!(sent.send(()).is_ok());
        });
        cx.notify();
    })?;
    received.await?;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let tab = w.tabs.get(w.active).context("Destination")?;
        ensure!(tab.path == "src/client.py" && w.tabs.len() == 2);
        let pos = tab
            .editor
            .update(cx, |editor, cx| {
                editor.selected_text_range(false, window, cx)
            })
            .context("Sélection Python")?
            .range;
        let target = "# 🌍\nclass Client:\n    ".encode_utf16().count();
        ensure!(pos == (target..target), "Python {pos:?} expected {target}");
        w.close(w.active, window, cx);
        w.open_symbols(true, window, cx);
        w.input
            .update(cx, |field, cx| field.set_text("reqsync", window, cx));
        Ok(())
    })??;
    wait_symbols(view, cx, "reqsync").await?;
    std::fs::write(source.join("client.py"), "# modifié\n")?;
    view.update_in(cx, |w, window, cx| {
        w.symbol_key(Command::Confirm, window, cx)
    })?;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(
            w.error && w.notice.contains("périmé"),
            "Stale result accepted: {}",
            w.notice
        );
        w.close(w.active, window, cx);
        w.close(0, window, cx);
        w.discard(window, cx);
        ensure!(w.tabs.is_empty());
        window.dismiss_virtual_keyboard();
        Ok(())
    })??;
    ensure!(std::fs::read_to_string(source.join("cache.rs"))? == base);
    for file in ["cache.rs", "client.py", "ignored.py", ".ignore"] {
        std::fs::remove_file(source.join(file))?
    }
    eprintln!(
        "ZED_IOS_SYMBOLS_OK UIKit · touch · Rust draft · ancestor · Python · ignored · stale"
    );
    Ok(())
}

async fn semantic_navigation(
    view: &gpui::WeakEntity<Workspace>,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    let pair = storage::paired().context("Mac LSP")?;
    let project = Project::Server(pair.server);
    let main = "dashboard.py";
    let original = "# Tableau de bord\r\n";
    let draft = "from pricing import total\nprint('🍎', total(3))\n";
    let offset = "# Tableau de bord\nfrom pricing import total\nprint('🍎', to"
        .encode_utf16()
        .count();
    let executor = cx.background_executor().clone();
    let request = async |path: &'static str, op: Operation| -> Result<Reply> {
        let project = project.clone();
        let pin = pair.pin.clone();
        executor
            .spawn(async move { storage::perform(&project, path, &op, Some(pin)) })
            .await
    };
    for (path, text) in [
        (main, original),
        (
            "pricing.py",
            "# Prix TTC\r\ndef total(quantity: int) -> int:\r\n    return quantity * 15\r\n",
        ),
        (
            "checkout.py",
            "from pricing import total\namount = total(2)\n",
        ),
        (
            "archive.py",
            "def total():\n    return 0\nprevious = total()\n",
        ),
    ] {
        ensure!(matches!(
            request(path, Operation::Copy(text.into())).await?,
            Reply::Created(_)
        ));
    }
    let (editor, commands) = check_definition(
        view,
        cx,
        "basedpyright",
        main,
        draft,
        offset,
        "pricing.py",
        "# Prix TTC\ndef ",
    )
    .await?;
    view.read_with(cx, |w, _| -> Result<()> {
        let state = w.symbols.as_ref().context("LSP references")?;
        ensure!(
            state.rows.len() == 5 && state.rows.iter().all(|r| r.path.as_ref() != "archive.py"),
            "LSP references {} {:?}",
            state.message,
            state
                .rows
                .iter()
                .map(|r| (&r.path, r.line))
                .collect::<Vec<_>>()
        );
        Ok(())
    })??;
    if std::env::var_os("ZED_IOS_LSP_CAPTURE").is_some() {
        eprintln!("ZED_IOS_LSP_VISIBLE");
        cx.background_executor()
            .timer(std::time::Duration::from_secs(3))
            .await;
    }
    view.update_in(cx, |w, window, cx| {
        w.input.update(cx, |input, cx| {
            input.set_text("checkout amount", window, cx)
        });
    })?;
    wait_symbols(view, cx, "checkout amount").await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let state = w.symbols.as_ref().context("Filtered references")?;
        ensure!(state.rows.len() == 1 && state.rows[0].line == 2);
        w.symbol_key(Command::Confirm, window, cx);
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let tab = w.tabs.get(w.active).context("Reference")?;
        ensure!(
            tab.path == "checkout.py",
            "LSP target {} {}",
            tab.path,
            w.notice
        );
        let range = tab
            .editor
            .update(cx, |e, cx| e.selected_text_range(false, window, cx))
            .context("Selected reference")?
            .range;
        ensure!(tab.editor.read(cx).text(cx).get(range) == Some("total"));
        w.close(w.active, window, cx);
        w.close(1, window, cx);
        editor.update(cx, |field, cx| {
            field.set_selected_text_range(offset..offset, window, cx)
        });
        window.request_virtual_keyboard();
        Ok(())
    })??;
    wait_responder(&commands, editor.entity_id(), true, cx).await?;
    commands.send(Command::Rename)?;
    wait_rename(view, cx).await?;
    let before = editor.read_with(cx, |editor, cx| editor.text(cx));
    let name = "montant";
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let state = w.rename.as_ref().context("Rename form")?;
        ensure!(
            state.old == "total" && w.input.read(cx).text(cx) == "total",
            "Symbol {} {}",
            state.old,
            state.error
        );
        w.input.update(cx, |field, cx| {
            field.replace_text_in_range(None, name, window, cx)
        });
        ensure!(w.input.read(cx).text(cx) == name, "Name not selected");
        w.apply(window, cx)
    })??;
    wait_rename(view, cx).await?;
    view.read_with(cx, |w, cx| -> Result<()> {
        let state = w.rename.as_ref().context("Rename")?;
        let preview = state
            .preview
            .as_ref()
            .with_context(|| format!("Preview {}", state.error))?;
        ensure!(
            preview.files.len() == 3
                && preview.files.values().map(Vec::len).sum::<usize>() == 5
                && !preview.files.contains_key("archive.py")
        );
        ensure!(w.tabs.len() == 1 && editor.read(cx).text(cx) == before);
        Ok(())
    })??;
    let Reply::Document(base, parent, _) = request("checkout.py", Operation::Read).await? else {
        anyhow::bail!("Read conflict target")
    };
    let modified = format!("# Concurrent\n{base}");
    ensure!(matches!(
        request(
            "checkout.py",
            Operation::Save {
                base,
                text: modified.clone(),
                parent
            }
        )
        .await?,
        Reply::Saved
    ));
    view.update_in(cx, |w, window, cx| w.apply(window, cx))??;
    wait_rename(view, cx).await?;
    SEARCH_HIT.set(None);
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let state = w.rename.as_ref().context("Conflict not detected")?;
        ensure!(
            state.preview.is_none() && state.error.contains("changé"),
            "Conflict {}",
            state.error
        );
        ensure!(w.tabs.len() == 1 && editor.read(cx).text(cx) == before);
        w.apply(window, cx)
    })??;
    wait_rename(view, cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        let state = w.rename.as_ref().context("Preview missing")?;
        let preview = state
            .preview
            .as_ref()
            .with_context(|| format!("Preview retry {}", state.error))?;
        ensure!(
            preview
                .files
                .get("checkout.py")
                .and_then(|hits| hits.first())
                .is_some_and(|hit| hit.line == 2)
        );
        Ok(())
    })??;
    for _ in 0..250 {
        if SEARCH_HIT.get().is_some() {
            break;
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(10))
            .await;
    }
    let position = SEARCH_HIT.get().context("Rename button missing")?;
    if std::env::var_os("ZED_IOS_RENAME_CAPTURE").is_some() {
        eprintln!("ZED_IOS_RENAME_VISIBLE");
        cx.background_executor()
            .timer(std::time::Duration::from_secs(3))
            .await;
    }
    let (sent, received) = futures::channel::oneshot::channel();
    view.update_in(cx, |_, window, cx| {
        window.on_next_frame(move |window, cx| {
            tap(position, window, cx);
            assert!(sent.send(()).is_ok());
        });
        cx.notify();
    })?;
    received.await?;
    wait_rename(view, cx).await?;
    let expect = |w: &Workspace, cx: &App, renamed: bool| -> Result<()> {
        ensure!(
            w.form.is_none() && w.tabs.len() == 3,
            "Apply rename {:?} {}",
            w.rename.as_ref().map(|s| &s.error),
            w.notice
        );
        for tab in &w.tabs {
            let original = match tab.path.as_str() {
                "checkout.py" => modified.clone(),
                "dashboard.py" => before.clone(),
                "pricing.py" => {
                    "# Prix TTC\ndef total(quantity: int) -> int:\n    return quantity * 15\n"
                        .into()
                }
                _ => anyhow::bail!("Unexpected tab {}", tab.path),
            };
            let wanted = if renamed {
                original.replace("total", name)
            } else {
                original
            };
            ensure!(
                tab.editor.read(cx).text(cx) == wanted,
                "Incorrect edit in {} after rename={renamed}",
                tab.path
            );
        }
        Ok(())
    };
    for (command, renamed) in [
        (Command::Undo, true),
        (Command::Redo, false),
        (Command::Undo, true),
    ] {
        view.update_in(cx, |w, window, cx| -> Result<()> {
            expect(w, cx, renamed)?;
            window.request_virtual_keyboard();
            cx.notify();
            Ok(())
        })??;
        wait_responder(&commands, editor.entity_id(), true, cx).await?;
        commands.send(command)?;
    }
    ensure!(
        matches!(request("checkout.py",Operation::Read).await?,Reply::Document(text,..) if text==modified)
    );
    ensure!(
        matches!(request("pricing.py",Operation::Read).await?,Reply::Document(text,..) if text.contains("def total(")&& text.contains("\r\n"))
    );
    ensure!(
        matches!(request(main,Operation::Read).await?,Reply::Document(text,..) if text==original)
    );
    view.update_in(cx, |w, window, cx| -> Result<()> {
        expect(w, cx, false)?;
        ensure!(w.tabs[0].dirty);
        window.request_virtual_keyboard();
        Ok(())
    })??;
    wait_responder(&commands, editor.entity_id(), true, cx).await?;
    commands.send(Command::Redo)?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        expect(w, cx, true)?;
        window.request_virtual_keyboard();
        Ok(())
    })??;
    wait_responder(&commands, editor.entity_id(), true, cx).await?;
    commands.send(Command::SaveAll)?;
    wait_for_storage(view, cx).await?;
    for (path, expected) in [
        (main, before.replace("total", name).replace('\n', "\r\n")),
        ("checkout.py", modified.replace("total", name)),
        (
            "pricing.py",
            "# Prix TTC\r\ndef montant(quantity: int) -> int:\r\n    return quantity * 15\r\n"
                .into(),
        ),
        (
            "archive.py",
            "def total():\n    return 0\nprevious = total()\n".into(),
        ),
    ] {
        let Reply::Document(actual, ..) = request(path, Operation::Read).await? else {
            anyhow::bail!("Read {path}")
        };
        ensure!(
            actual == expected,
            "Batch content {path} {actual:?} expected {expected:?}"
        );
    }
    view.update_in(cx, |w, window, cx| -> Result<()> {
        expect(w, cx, true)?;
        ensure!(
            w.tabs.iter().all(|t| !t.dirty) && !w.error,
            "SSH save all {}",
            w.notice
        );
        for i in (0..3).rev() {
            w.close(i, window, cx);
            if matches!(w.form, Some(Form::Close(..))) {
                w.discard(window, cx)
            }
        }
        ensure!(w.tabs.is_empty());
        window.dismiss_virtual_keyboard();
        Ok(())
    })??;
    eprintln!(
        "ZED_IOS_RENAME_OK F2 · prepare · preview · stale · touch · 3 files · undo · redo · drafts"
    );
    eprintln!("ZED_IOS_SAVE_ALL_SSH_OK UIKit · 3 files · CRLF · homonym unchanged");
    typescript_navigation(view, cx).await?;
    rust_navigation(view, cx).await?;
    file_diagnostics(view, cx).await?;
    remote_completions(view, cx).await?;
    eprintln!(
        "ZED_IOS_LSP_OK basedpyright · UIKit F12 · back · references · homonym · UTF-16 · CRLF · draft unchanged"
    );
    Ok(())
}

async fn check_definition(
    view: &gpui::WeakEntity<Workspace>,
    cx: &mut gpui::AsyncWindowContext,
    server: &str,
    main: &str,
    draft: &str,
    offset: usize,
    module: &str,
    prefix: &str,
) -> Result<(Entity<Editor>, EditorCommands)> {
    view.update_in(cx, |w, window, cx| w.choose(main.into(), false, window, cx))?;
    wait_for_storage(view, cx).await?;
    let (editor, commands) = view.update_in(cx, |w, window, cx| -> Result<_> {
        let editor = w.tabs.first().context("LSP tab")?.editor.clone();
        ensure!(w.navigation_server() == Some(server), "No LSP {}", w.notice);
        editor.update(cx, |editor, cx| {
            let end = editor.text(cx).encode_utf16().count();
            editor.set_selected_text_range(end..end, window, cx);
            editor.replace_text_in_range(None, draft, window, cx);
            editor.set_selected_text_range(offset..offset, window, cx);
        });
        window.request_virtual_keyboard();
        Ok((editor, EditorCommands::for_window(window).context("UIKit")?))
    })??;
    wait_responder(&commands, editor.entity_id(), true, cx).await?;
    let text = editor.read_with(cx, |e, cx| e.text(cx));
    ensure!(
        text.ends_with(draft),
        "Indentation changed before F12 {server} {text:?}"
    );
    commands.send(Command::Definition)?;
    for _ in 0..2100 {
        if view.read_with(cx, |w, _| {
            !w.busy && w.symbols.as_ref().is_none_or(|s| !s.pending)
        })? {
            break;
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(10))
            .await;
    }
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let tab = w.tabs.get(w.active).context("Definition")?;
        ensure!(
            tab.path == module && w.tabs.len() == 2,
            "Definition {} {} {:?}",
            tab.path,
            w.notice,
            w.symbols.as_ref().map(|s| (&s.message, s.rows.len()))
        );
        let pos = tab
            .editor
            .update(cx, |e, cx| e.selected_text_range(false, window, cx))
            .context("Definition cursor")?
            .range;
        let target = prefix.encode_utf16().count();
        ensure!(pos == (target..target), "Definition cursor {pos:?}");
        w.navigate_history(true, window, cx);
        ensure!(w.tabs[w.active].path == main && w.tabs[w.active].dirty);
        let back = editor
            .update(cx, |e, cx| e.selected_text_range(false, window, cx))
            .context("History cursor")?
            .range;
        ensure!(back == (offset..offset), "LSP back {back:?}");
        window.request_virtual_keyboard();
        Ok(())
    })??;
    wait_responder(&commands, editor.entity_id(), true, cx).await?;
    commands.send(Command::References)?;
    wait_symbols(view, cx, "").await?;
    Ok((editor, commands))
}

thread_local! {
    static DIAGNOSTIC_FILTER:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
}

pub(super) fn locate_diagnostic_filter(header: gpui::Div) -> gpui::Div {
    header.on_children_prepainted(|bounds, _, _| {
        if let Some(field) = bounds.first() {
            DIAGNOSTIC_FILTER.set(Some(field.center()));
        }
    })
}

pub(super) async fn completion_menu(
    view: &gpui::WeakEntity<Workspace>,
    editor: &Entity<Editor>,
    label: &str,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<gpui::Point<gpui::Pixels>> {
    editor_menu(
        view,
        editor,
        label,
        Editor::has_visible_completions_menu,
        cx,
    )
    .await
}

async fn editor_menu(
    view: &gpui::WeakEntity<Workspace>,
    editor: &Entity<Editor>,
    label: &str,
    visible: fn(&Editor) -> bool,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<gpui::Point<gpui::Pixels>> {
    for _ in 0..1400 {
        if let Some(point) = editor.read_with(cx, |editor, _| {
            if !visible(editor) {
                return None;
            }
            let menu = editor.context_menu().borrow();
            let scroll = menu.as_ref()?.primary_scroll_handle();
            let state = scroll.0.borrow();
            let bounds = state.base_handle.bounds();
            let row = state.last_item_size?.item.height;
            let editor_bounds = editor.last_bounds()?;
            if row < px(44.)
                || bounds.size.height < row
                || bounds.right() > editor_bounds.right()
                || bounds.left() < editor_bounds.left()
            {
                return None;
            }
            Some(gpui::point(bounds.center().x, bounds.top() + row / 2.))
        }) {
            return Ok(point);
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(10))
            .await;
    }
    let notice = view.read_with(cx, |w, _| w.notice.clone())?;
    anyhow::bail!("No editor menu {label} {notice:?}")
}

async fn open_completion_file(
    view: &gpui::WeakEntity<Workspace>,
    path: &str,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<(Entity<Editor>, EditorCommands)> {
    view.update_in(cx, |w, window, cx| w.choose(path.into(), false, window, cx))?;
    wait_for_storage(view, cx).await?;
    let (editor, commands) = view.update_in(cx, |w, window, cx| -> Result<_> {
        let tab = w.tabs.get(w.active).context("Completion document")?;
        ensure!(tab.path == path && w.tabs.len() == 1);
        tab.editor.update(cx, |e, cx| {
            let end = e.text(cx).encode_utf16().count();
            e.set_selected_text_range(end..end, window, cx);
        });
        window.request_virtual_keyboard();
        Ok((
            tab.editor.clone(),
            EditorCommands::for_window(window).context("UIKit completion")?,
        ))
    })??;
    wait_responder(&commands, editor.entity_id(), true, cx).await?;
    Ok((editor, commands))
}

fn close_completion_file(
    w: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Result<()> {
    w.close(0, window, cx);
    if matches!(w.form, Some(Form::Close(..))) {
        w.discard(window, cx);
    }
    ensure!(w.tabs.is_empty());
    window.dismiss_virtual_keyboard();
    Ok(())
}

async fn word_completion(
    view: &gpui::WeakEntity<Workspace>,
    directory: &std::path::Path,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    let path = "vocabulaire.txt";
    let source = "cafetière\n🍎 cafe";
    std::fs::write(directory.join(path), source)?;
    let (editor, commands) = open_completion_file(view, path, cx).await?;
    commands.send(Command::WordCompletions)?;
    completion_menu(view, &editor, "cafetière", cx).await?;
    commands.send(Command::Confirm)?;
    ensure!(
        editor.read_with(cx, |e, cx| e.text(cx)) == "cafetière\n🍎 cafetière",
        "Local word {}",
        editor.read_with(cx, |e, cx| e.text(cx))
    );
    commands.send(Command::Undo)?;
    ensure!(editor.read_with(cx, |e, cx| e.text(cx)) == source);
    view.update_in(cx, close_completion_file)??;
    ensure!(std::fs::read_to_string(directory.join(path))? == source);
    eprintln!("ZED_IOS_WORD_COMPLETION_OK UIKit · native menu · Unicode · undo · disk unchanged");
    Ok(())
}

async fn remote_completions(
    view: &gpui::WeakEntity<Workspace>,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    let pair = storage::paired().context("Mac completions")?;
    let project = Project::Server(pair.server);
    let path = "commande.ts";
    let source = "import { panier } from './catalogue';\r\n";
    let creation = cx
        .background_executor()
        .spawn(async move {
            let cart = storage::perform(
                &project,
                "cart.py",
                &Operation::Copy("class Cart:\n    def price(self): return 42\n".into()),
                Some(pair.pin.clone()),
            )?;
            ensure!(matches!(cart, Reply::Created(_)));
            let catalogue = "export const panier = {montant:42, monnaie:'EUR', mois:5};";
            let created = storage::perform(
                &project,
                "catalogue.ts",
                &Operation::Copy(catalogue.into()),
                Some(pair.pin.clone()),
            )?;
            ensure!(matches!(created, Reply::Created(_)));
            storage::perform(
                &project,
                path,
                &Operation::Copy(source.into()),
                Some(pair.pin),
            )
        })
        .await?;
    ensure!(matches!(creation, Reply::Created(_)));
    let (editor, commands) = open_completion_file(view, path, cx).await?;
    let draft = "\"🍎\"; panier.mo";
    let before = source.replace("\r\n", "\n") + draft;
    view.update_in(cx, |_, window, cx| {
        editor.update(cx, |e, cx| {
            e.replace_text_in_range(None, draft, window, cx);
            e.buffer()
                .update(cx, |buffer, cx| buffer.finalize_last_transaction(cx));
        })
    })?;
    commands.send(Command::Completions)?;
    completion_menu(view, &editor, "montant", cx).await?;
    if std::env::var_os("ZED_IOS_COMPLETION_CAPTURE").is_some() {
        eprintln!("ZED_IOS_COMPLETION_VISIBLE");
        cx.background_executor()
            .timer(std::time::Duration::from_secs(3))
            .await;
    }
    commands.send(Command::Next)?;
    commands.send(Command::Previous)?;
    commands.send(Command::Dismiss)?;
    ensure!(
        editor.read_with(cx, |e, cx| !e.has_visible_completions_menu()
            && e.text(cx) == before),
        "Escape rewrote draft"
    );
    view.update_in(cx, |_, window, cx| {
        editor.update(cx, |e, cx| {
            e.replace_text_in_range(None, "n", window, cx);
            e.replace_text_in_range(None, "t", window, cx);
            e.buffer()
                .update(cx, |buffer, cx| buffer.finalize_last_transaction(cx));
        })
    })?;
    let point = completion_menu(view, &editor, "montant", cx).await?;
    let (sent, received) = futures::channel::oneshot::channel();
    view.update_in(cx, |_, window, cx| {
        window.on_next_frame(move |window, cx| {
            tap(point, window, cx);
            assert!(sent.send(()).is_ok());
        });
        cx.notify();
    })?;
    received.await?;
    ensure!(
        editor.read_with(cx, |e, cx| e.text(cx)) == before.clone() + "ntant",
        "Touch {:?}",
        editor.read_with(cx, |e, cx| e.text(cx))
    );
    wait_responder(&commands, editor.entity_id(), true, cx).await?;
    commands.send(Command::Undo)?;
    ensure!(
        editor.read_with(cx, |e, cx| e.text(cx)) == before + "nt",
        "Completion undo"
    );
    view.update_in(cx, close_completion_file)??;
    view.update_in(cx, |w, _, _| -> Result<()> {
        w.snippets.install(
            "qa-print".into(),
            std::collections::BTreeMap::from([(
                "python".to_owned(),
                snippets::parse(r#"{"Counterexample":{"prefix":"print","body":"print($1)"}}"#)?,
            )]),
        );
        ensure!(w.snippets.has_prefix("python", "pri"));
        Ok(())
    })??;
    for (path, draft, prefix, expected) in [
        (
            "checkout.py",
            "\nfrom cart import Cart\nprint('🍎', Cart().pri)\n",
            "Cart().pri",
            "Cart().price",
        ),
        (
            "pricing.py",
            "\nclass Cart:\n    def price(self): return 42\nprint('🍎', Cart().pri)\n",
            "Cart().pri",
            "Cart().price",
        ),
        (
            "boutique/lib.rs",
            "\nstruct Cart;\nimpl Cart { fn price(&self, n:i32)->i32 {n*2} }\nfn run(){ let _ = \"🍎\"; Cart.pri }\n",
            "Cart.pri",
            "Cart.price(n)",
        ),
    ] {
        let (editor, commands) = open_completion_file(view, path, cx).await?;
        let source = view.update_in(cx, |_, window, cx| {
            editor.update(cx, |e, cx| -> Result<_> {
                e.replace_text_in_range(None, draft, window, cx);
                let text = e.text(cx);
                let index = text.rfind(prefix).context("Completion anchor")? + prefix.len();
                let end = text[..index].encode_utf16().count();
                e.set_selected_text_range(end..end, window, cx);
                e.buffer()
                    .update(cx, |buffer, cx| buffer.finalize_last_transaction(cx));
                Ok(text)
            })
        })??;
        commands.send(Command::Completions)?;
        if path == "checkout.py" {
            ensure!(
                !source.contains("price"),
                "Word fallback would hide a missing LSP result"
            );
        }
        completion_menu(view, &editor, expected, cx).await?;
        commands.send(Command::Confirm)?;
        let result = editor.read_with(cx, |e, cx| e.text(cx));
        ensure!(
            result == source.replace(prefix, expected),
            "Completion {path} {result:?}"
        );
        if path.ends_with(".rs") {
            let placeholder = result.rfind("(n)").context("Rust argument")? + 1;
            let position = result[..placeholder].encode_utf16().count();
            let selected = view.update_in(cx, |_, window, cx| {
                editor.update(cx, |e, cx| {
                    e.selected_text_range(false, window, cx).map(|s| s.range)
                })
            })?;
            ensure!(
                selected == Some(position..position + 1),
                "Snippet placeholder {selected:?}"
            );
        }
        commands.send(Command::Undo)?;
        ensure!(
            editor.read_with(cx, |e, cx| e.text(cx)) == source,
            "{path} undo"
        );
        view.update_in(cx, close_completion_file)??;
    }
    view.update_in(cx, |w, _, _| w.snippets.uninstall("qa-print"))?;
    eprintln!(
        "ZED_IOS_COMPLETION_OK vtsls · basedpyright · rust-analyzer · draft · import · native menu · UIKit · Escape · automatic · touch · snippet · undo · member precedence"
    );
    Ok(())
}

async fn file_diagnostics(
    view: &gpui::WeakEntity<Workspace>,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    let pair = storage::paired().context("Mac diagnostics")?;
    let project = Project::Server(pair.server);
    let path = "facture.ts";
    let original = "export {};\r\n";
    let draft =
        "const fruit = \"🍎\"; const prix: number = \"quinze\";\nconst devise: string = 42;\n";
    let source = original.replace("\r\n", "\n") + draft;
    let creation = cx
        .background_executor()
        .spawn(async move {
            storage::perform(
                &project,
                path,
                &Operation::Copy(original.into()),
                Some(pair.pin),
            )
        })
        .await?;
    ensure!(matches!(creation, Reply::Created(_)));
    view.update_in(cx, |w, window, cx| w.choose(path.into(), false, window, cx))?;
    wait_for_storage(view, cx).await?;
    let (editor, commands) = view.update_in(cx, |w, window, cx| -> Result<_> {
        let tab = w.tabs.first().context("Diagnostics tab")?;
        ensure!(tab.path == path && w.tabs.len() == 1);
        let editor = tab.editor.clone();
        editor.update(cx, |field, cx| {
            let end = field.text(cx).encode_utf16().count();
            field.set_selected_text_range(end..end, window, cx);
            field.replace_text_in_range(None, draft, window, cx);
            field.set_selected_text_range(0..0, window, cx);
        });
        ensure!(editor.read(cx).text(cx) == source);
        window.request_virtual_keyboard();
        Ok((
            editor,
            EditorCommands::for_window(window).context("UIKit diagnostics")?,
        ))
    })??;
    wait_responder(&commands, editor.entity_id(), true, cx).await?;
    commands.send(Command::NextDiagnostic)?;
    wait_symbols(view, cx, "").await?;
    view.read_with(cx, |w, cx| -> Result<()> {
        let state = w.symbols.as_ref().context("Diagnostics panel")?;
        ensure!(
            state
                .rows
                .iter()
                .filter(|row| row.label.contains("2322"))
                .count()
                == 2,
            "Diagnostics {} {:?}",
            state.message,
            state.rows.iter().map(|r| &r.label).collect::<Vec<_>>()
        );
        ensure!(
            state
                .rows
                .iter()
                .take(2)
                .all(|row| row.label.contains("2322")),
            "Severity ordering"
        );
        let entries = w.tabs[0].buffer.read(cx).buffer_diagnostics(None);
        ensure!(
            entries
                .iter()
                .filter(|entry| entry.diagnostic.severity == lsp::DiagnosticSeverity::ERROR)
                .count()
                == 2
        );
        ensure!(w.tabs[0].dirty && editor.read(cx).text(cx) == source);
        Ok(())
    })??;
    if std::env::var_os("ZED_IOS_DIAGNOSTICS_CAPTURE").is_some() {
        eprintln!("ZED_IOS_DIAGNOSTICS_VISIBLE");
        cx.background_executor()
            .timer(std::time::Duration::from_secs(3))
            .await;
    }
    let filter = view.update_in(cx, |w, window, cx| -> Result<_> {
        ensure!(
            !w.input.focus_handle(cx).is_focused(window),
            "Unexpected keyboard on diagnostics"
        );
        let center = DIAGNOSTIC_FILTER.get().context("Filter not painted")?;
        window.on_next_frame(move |window, cx| tap(center, window, cx));
        cx.notify();
        Ok(w.input.entity_id())
    })??;
    wait_responder(&commands, filter, false, cx).await?;
    SEARCH_HIT.set(None);
    view.update_in(cx, |w, window, cx| {
        w.input
            .update(cx, |field, cx| field.set_text("prix 2322", window, cx));
    })?;
    wait_symbols(view, cx, "prix 2322").await?;
    view.read_with(cx, |w, _| -> Result<()> {
        let state = w.symbols.as_ref().context("Diagnostics filter")?;
        ensure!(state.rows.len() == 1 && state.rows[0].line == 2);
        Ok(())
    })??;
    for _ in 0..200 {
        if SEARCH_HIT.get().is_some() {
            break;
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(10))
            .await;
    }
    let position = SEARCH_HIT.get().context("Missing diagnostic row")?;
    let (sent, received) = futures::channel::oneshot::channel();
    view.update_in(cx, |_, window, cx| {
        window.on_next_frame(move |window, cx| {
            tap(position, window, cx);
            assert!(sent.send(()).is_ok());
        });
        cx.notify();
    })?;
    received.await?;
    wait_for_storage(view, cx).await?;
    let expected = |name: &str| -> Result<usize> {
        Ok(source
            .split_once(name)
            .context("Diagnostic target")?
            .0
            .encode_utf16()
            .count())
    };
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let range = editor
            .update(cx, |e, cx| e.selected_text_range(false, window, cx))
            .context("Diagnostic selection")?
            .range;
        let start = expected("prix")?;
        ensure!(
            w.form.is_none() && range == (start..start + 4),
            "Tap {range:?} expected {start} {}",
            w.notice
        );
        editor.update(cx, |e, cx| e.set_selected_text_range(0..0, window, cx));
        window.request_virtual_keyboard();
        Ok(())
    })??;
    for (command, target) in [
        (Command::NextDiagnostic, "prix"),
        (Command::NextDiagnostic, "devise"),
        (Command::PreviousDiagnostic, "prix"),
    ] {
        wait_responder(&commands, editor.entity_id(), true, cx).await?;
        commands.send(command)?;
        view.update_in(cx, |w, window, cx| -> Result<()> {
            let range = editor
                .update(cx, |e, cx| e.selected_text_range(false, window, cx))
                .context("Diagnostic cursor")?
                .range;
            ensure!(
                range.start == expected(target)?,
                "F8 {range:?} {target} {}",
                w.notice
            );
            Ok(())
        })??;
    }
    view.update_in(cx, |_, window, cx| {
        editor.update(cx, |e, cx| {
            e.replace_text_in_range(
                Some(0..source.encode_utf16().count()),
                "export {};\n",
                window,
                cx,
            )
        });
    })?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(
            w.tabs[0]
                .buffer
                .read(cx)
                .buffer_diagnostics(None)
                .is_empty(),
            "Old diagnostics retained"
        );
        window.dispatch_action(Box::new(diagnostics::DeployCurrentFile), cx);
        Ok(())
    })??;
    wait_symbols(view, cx, "").await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let state = w.symbols.as_ref().context("Diagnostics recheck")?;
        ensure!(
            state.rows.is_empty() && state.lookup.as_ref().is_some_and(|l| l.report.is_some()),
            "Recheck failed {}",
            state.message
        );
        w.dismiss(window, cx);
        w.close(0, window, cx);
        if matches!(w.form, Some(Form::Close(..))) {
            w.discard(window, cx);
        }
        ensure!(w.tabs.is_empty());
        window.dismiss_virtual_keyboard();
        Ok(())
    })??;
    for (path, draft, code, target) in [
        (
            "pricing.py",
            "\nprix: int = \"texte\"\n",
            "reportAssignmentType",
            "\"texte\"",
        ),
        (
            "boutique/lib.rs",
            "\npub fn facturer() { let _ = ; }\n",
            "syntax-error",
            ";",
        ),
    ] {
        view.update_in(cx, |w, window, cx| w.choose(path.into(), false, window, cx))?;
        wait_for_storage(view, cx).await?;
        let source = view.update_in(cx, |w, window, cx| -> Result<_> {
            let tab = w.tabs.first().context("Language diagnostics")?;
            ensure!(tab.path == path);
            let source = tab.editor.update(cx, |e, cx| {
                let end = e.text(cx).encode_utf16().count();
                e.set_selected_text_range(end..end, window, cx);
                e.replace_text_in_range(None, draft, window, cx);
                e.text(cx)
            });
            w.navigate_symbol(Method::Diagnostics, window, cx);
            Ok(source)
        })??;
        wait_symbols(view, cx, "").await?;
        view.update_in(cx, |w, window, cx| -> Result<()> {
            let state = w.symbols.as_ref().context("Diagnostics panel")?;
            ensure!(
                state.rows.iter().any(|r| r.label.contains(code)),
                "Missing {code} {}",
                state.message
            );
            let tab = w.tabs.first().context("Diagnostic buffer")?;
            let buffer = tab.buffer.read(cx);
            let entries = buffer.buffer_diagnostics(None);
            let entry = entries
                .iter()
                .find(|e| e.diagnostic.code == Some(lsp::NumberOrString::String(code.into())))
                .context("Missing native diagnostic")?;
            let start = buffer.offset_for_anchor(&entry.range.start);
            let end = buffer.offset_for_anchor(&entry.range.end);
            ensure!(
                source.get(start..end) == Some(target) && Some(start) == source.rfind(target),
                "Span {path} {start}..{end}"
            );
            w.dismiss(window, cx);
            w.close(0, window, cx);
            if matches!(w.form, Some(Form::Close(..))) {
                w.discard(window, cx);
            }
            ensure!(w.tabs.is_empty());
            window.dismiss_virtual_keyboard();
            Ok(())
        })??;
    }
    eprintln!(
        "ZED_IOS_DIAGNOSTICS_OK vtsls · basedpyright · rust-analyzer · native buffer · filter · touch · UTF-16 · F8 · Shift-F8 · invalidate · recheck"
    );
    Ok(())
}

async fn rust_navigation(
    view: &gpui::WeakEntity<Workspace>,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    let pair = storage::paired().context("Mac Rust")?;
    let project = Project::Server(pair.server);
    let main = "boutique/lib.rs";
    let module = "boutique/prix.rs";
    let source = "mod prix;\r\nfn total() -> i32 { 0 }\r\n";
    let definition = "/// Prix TTC\r\npub fn total(q: i32) -> i32 { q * 15 }\r\n";
    let draft = "pub fn panier() -> i32 {\n    let _ = \"🍎\"; prix::total(3) + total()\n}\n";
    for (path, operation) in [
        ("boutique", Operation::NewFolder),
        (main, Operation::Copy(source.into())),
        (module, Operation::Copy(definition.into())),
    ] {
        let project = project.clone();
        let pin = pair.pin.clone();
        let reply = cx
            .background_executor()
            .spawn(async move { storage::perform(&project, path, &operation, Some(pin)) })
            .await?;
        ensure!(matches!(reply, Reply::Created(_)), "Create {path}");
    }
    let before = source.replace("\r\n", "\n") + draft;
    let (prefix, _) = before.split_once("total(3)").context("Rust call")?;
    let offset = prefix.encode_utf16().count() + 2;
    let (editor, commands) = check_definition(
        view,
        cx,
        "rust-analyzer",
        main,
        draft,
        offset,
        module,
        "/// Prix TTC\npub fn ",
    )
    .await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let state = w.symbols.as_ref().context("Rust references")?;
        ensure!(
            state.rows.len() == 2
                && state
                    .rows
                    .iter()
                    .any(|r| r.path.as_ref() == main && r.line == 4)
                && state
                    .rows
                    .iter()
                    .any(|r| r.path.as_ref() == module && r.line == 2),
            "Rust references {} {}",
            state.message,
            state.rows.len()
        );
        w.dismiss(window, cx);
        window.request_virtual_keyboard();
        Ok(())
    })??;
    wait_responder(&commands, editor.entity_id(), true, cx).await?;
    commands.send(Command::Rename)?;
    wait_rename(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let state = w.rename.as_ref().context("Rust rename")?;
        ensure!(
            state.old == "total",
            "Rust symbol {} {}",
            state.old,
            state.error
        );
        w.input
            .update(cx, |field, cx| field.set_text("montant", window, cx));
        w.apply(window, cx)
    })??;
    wait_rename(view, cx).await?;
    view.read_with(cx, |w, cx| -> Result<()> {
        let state = w.rename.as_ref().context("Rust preview")?;
        let preview = state
            .preview
            .as_ref()
            .with_context(|| format!("Rust {}", state.error))?;
        ensure!(preview.files.len() == 2 && preview.files.values().all(|hits| hits.len() == 1));
        ensure!(editor.read(cx).text(cx) == before);
        Ok(())
    })??;
    if std::env::var_os("ZED_IOS_RUST_CAPTURE").is_some() {
        eprintln!("ZED_IOS_RUST_VISIBLE");
        cx.background_executor()
            .timer(std::time::Duration::from_secs(3))
            .await;
    }
    view.update_in(cx, |w, window, cx| w.apply(window, cx))??;
    wait_rename(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(
            w.form.is_none() && w.tabs.len() == 2,
            "Rust apply {}",
            w.notice
        );
        ensure!(editor.read(cx).text(cx) == before.replace("prix::total", "prix::montant"));
        let tab = w
            .tabs
            .iter()
            .find(|t| t.path == module)
            .context("Rust module")?;
        ensure!(
            tab.editor.read(cx).text(cx)
                == definition.replace("\r\n", "\n").replace("total", "montant")
        );
        ensure!(w.tabs.iter().all(|t| t.dirty));
        for index in (0..2).rev() {
            w.close(index, window, cx);
            if matches!(w.form, Some(Form::Close(..))) {
                w.discard(window, cx);
            }
        }
        ensure!(w.tabs.is_empty());
        window.dismiss_virtual_keyboard();
        Ok(())
    })??;
    eprintln!(
        "ZED_IOS_RUST_OK rust-analyzer · F12 · references · F2 · 2 modules · homonym · UTF-16 · CRLF"
    );
    Ok(())
}

async fn typescript_navigation(
    view: &gpui::WeakEntity<Workspace>,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    let source = concat!(
        "interface Cache { get(): number }\n",
        "class Live implements Cache { get(){ return 1 } }\n",
        "const instance: Cache = new Live()\n",
        "instance.get()\n"
    );
    let pair = storage::paired().context("Mac LSP")?;
    let project = Project::Server(pair.server);
    let path = "cache.ts";
    let creation = cx
        .background_executor()
        .spawn(async move {
            storage::perform(
                &project,
                path,
                &Operation::Copy(source.into()),
                Some(pair.pin),
            )
        })
        .await?;
    ensure!(matches!(creation, Reply::Created(_)));
    view.update_in(cx, |w, window, cx| w.choose(path.into(), false, window, cx))?;
    wait_for_storage(view, cx).await?;
    let (editor, commands) = view.update_in(cx, |w, window, _| -> Result<_> {
        let tab = w.tabs.first().context("TypeScript tab")?;
        ensure!(tab.path == path && w.navigation_server() == Some("vtsls"));
        window.request_virtual_keyboard();
        Ok((
            tab.editor.clone(),
            EditorCommands::for_window(window).context("UIKit")?,
        ))
    })??;
    for (command, symbol, target) in [
        (Command::TypeDefinition, "instance", "Cache"),
        (Command::Implementation, "Cache", "Live"),
    ] {
        view.update_in(cx, |_, window, cx| -> Result<()> {
            let offset = source.rfind(symbol).context("Target")? + 1;
            editor.update(cx, |e, cx| {
                e.set_selected_text_range(offset..offset, window, cx)
            });
            window.request_virtual_keyboard();
            cx.notify();
            Ok(())
        })??;
        wait_responder(&commands, editor.entity_id(), true, cx).await?;
        commands.send(command)?;
        for _ in 0..2100 {
            if view.read_with(cx, |w, _| {
                !w.busy && w.symbols.as_ref().is_none_or(|s| !s.pending)
            })? {
                break;
            }
            cx.background_executor()
                .timer(std::time::Duration::from_millis(10))
                .await;
        }
        view.update_in(cx, |w, window, cx| -> Result<()> {
            // The global interface also merges with Cache in lib.dom.d.ts.
            // That declaration must not be opened outside the paired root.
            if command == Command::TypeDefinition {
                let state = w
                    .symbols
                    .as_ref()
                    .context("External definition should require a choice")?;
                let report = state
                    .lookup
                    .as_ref()
                    .and_then(|lookup| lookup.report.as_ref())
                    .context("Type report")?;
                ensure!(
                    report.partial && state.rows.len() == 1 && state.rows[0].path.as_ref() == path,
                    "Type not confined to project"
                );
                w.symbol_key(Command::Confirm, window, cx);
            }
            let range = editor
                .update(cx, |e, cx| e.selected_text_range(false, window, cx))
                .context("TypeScript selection")?
                .range;
            let position = source.find(target).context("Type definition")?;
            ensure!(
                w.form.is_none() && range == (position..position),
                "{command:?} {range:?} expected {position} {:?} {}",
                w.symbols.as_ref().map(|s| (&s.message, s.rows.len())),
                w.notice
            );
            window.request_virtual_keyboard();
            Ok(())
        })??;
    }
    wait_responder(&commands, editor.entity_id(), true, cx).await?;
    view.update_in(cx, |_, window, cx| {
        window.dispatch_action(Box::new(editor::actions::Hover), cx)
    })?;
    wait_symbols(view, cx, "").await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let state = w.symbols.as_ref().context("Documentation")?;
        let report = state
            .lookup
            .as_ref()
            .and_then(|lookup| lookup.report.as_ref())
            .with_context(|| format!("Documentation {}", state.message))?;
        ensure!(
            report.server == "vtsls" && report.description.contains("Live"),
            "Documentation {}",
            report.description
        );
        w.dismiss(window, cx);
        window.request_virtual_keyboard();
        Ok(())
    })??;
    wait_responder(&commands, editor.entity_id(), true, cx).await?;
    view.update_in(cx, |_, window, cx| {
        window.dispatch_action(Box::new(editor::actions::Rename), cx)
    })?;
    wait_rename(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let state = w.rename.as_ref().context("Rename GPUI")?;
        ensure!(
            state.old == "Live",
            "TypeScript rename {} {}",
            state.old,
            state.error
        );
        w.input
            .update(cx, |field, cx| field.set_text("LiveCache", window, cx));
        window.dispatch_action(Box::new(editor::actions::ConfirmRename), cx);
        Ok(())
    })??;
    wait_rename(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let state = w.rename.as_ref().context("TypeScript review")?;
        ensure!(
            state
                .preview
                .as_ref()
                .is_some_and(|p| p.files.get(path).is_some_and(|hits| hits.len() == 2)),
            "Preview GPUI {}",
            state.error
        );
        w.input
            .update(cx, |field, cx| field.set_text("AnotherCache", window, cx));
        Ok(())
    })??;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(
            w.rename.as_ref().is_some_and(|s| s.preview.is_none()),
            "Stale preview after editing name"
        );
        w.dismiss(window, cx);
        ensure!(!w.tabs[0].dirty && editor.read(cx).text(cx) == source);
        w.close(0, window, cx);
        ensure!(w.tabs.is_empty());
        window.dismiss_virtual_keyboard();
        Ok(())
    })??;
    eprintln!(
        "ZED_IOS_TYPESCRIPT_OK vtsls · type · implementation · GPUI hover · rename · preview invalidation · cancel"
    );
    Ok(())
}

async fn wait_rename(
    view: &gpui::WeakEntity<Workspace>,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    for _ in 0..2200 {
        if view.read_with(cx, |w, _| w.rename.as_ref().is_none_or(|s| !s.pending))? {
            return Ok(());
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(10))
            .await;
    }
    anyhow::bail!("Rename timed out")
}

async fn batch_save_local(
    view: &gpui::WeakEntity<Workspace>,
    directory: &std::path::Path,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    let names = ["batch-a.py", "batch-b.py"];
    for name in names {
        std::fs::write(directory.join(name), "pass\r\n")?;
        view.update_in(cx, |w, window, cx| w.choose(name.into(), false, window, cx))?;
        wait_for_storage(view, cx).await?;
        view.update_in(cx, |w, window, cx| -> Result<()> {
            let tab = w.tabs.get(w.active).context("Save tab")?;
            ensure!(tab.path == name);
            tab.editor.update(cx, |editor, cx| {
                editor.set_selected_text_range(0..0, window, cx);
                editor.replace_text_in_range(None, "# 🍎\n", window, cx);
            });
            Ok(())
        })??;
    }
    let second = directory.join(names[1]);
    std::fs::write(&second, "# externe\r\n")?;
    view.update_in(cx, |w, window, cx| w.save_all(window, cx))?;
    wait_for_storage(view, cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        ensure!(
            w.error && w.notice.contains(names[1]) && w.tabs.iter().all(|t| t.dirty),
            "Save conflict {}",
            w.notice
        );
        Ok(())
    })??;
    ensure!(
        std::fs::read_to_string(directory.join(names[0]))? == "pass\r\n"
            && std::fs::read_to_string(&second)? == "# externe\r\n"
    );
    std::fs::write(&second, "pass\r\n")?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        w.save_all(window, cx);
        ensure!(w.busy);
        w.tabs[1].editor.update(cx, |editor, cx| {
            editor.set_selected_text_range(0..0, window, cx);
            editor.replace_text_in_range(None, "# suite\n", window, cx);
        });
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    for name in names {
        ensure!(
            std::fs::read_to_string(directory.join(name))? == "# 🍎\r\npass\r\n",
            "Save batch {name}"
        );
    }
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(
            !w.tabs[0].dirty
                && w.tabs[1].dirty
                && w.tabs[1].editor.read(cx).text(cx).starts_with("# suite"),
            "Late save {}",
            w.notice
        );
        w.save_all(window, cx);
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    ensure!(std::fs::read_to_string(&second)? == "# suite\r\n# 🍎\r\npass\r\n");
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(
            !w.error && w.tabs.iter().all(|t| !t.dirty),
            "Last save {}",
            w.notice
        );
        w.close(1, window, cx);
        w.close(0, window, cx);
        ensure!(w.tabs.is_empty());
        Ok(())
    })??;
    for name in names {
        std::fs::remove_file(directory.join(name))?
    }
    eprintln!("ZED_IOS_SAVE_ALL_OK local · conflict · concurrent edit · retry");
    Ok(())
}

async fn snippet_library(
    view: &gpui::WeakEntity<Workspace>,
    directory: &std::path::Path,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    // This test checks exact counts for user and project snippets independently of installed packs.
    let previous = view.update(cx, |w, _| std::mem::take(&mut w.snippets))?;
    let path = "extraits.ts";
    let source = "// 🍎\n";
    std::fs::write(directory.join(path), source)?;
    let (editor, commands) = open_completion_file(view, path, cx).await?;
    let json = r#"{
  // TypeScript
  "Déclaration": {
    "prefix": ["decl", "constante"],
    "body": "const ${1:nom} = ${2:42}; $1$0",
    "description": "Déclarer une constante"
  },
  "Niveau": {
    "prefix": "niveau",
    "body": "log.${1|info,warn,error|}($0)"
  }
}"#;
    view.update_in(cx, |_, window, cx| {
        window.dispatch_action(Box::new(snippets::ConfigureSnippets), cx);
    })?;
    view.update_in(cx, |w, window, cx| {
        w.edit_snippets(false, window, cx);
    })?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let field = w
            .snippet_sheet
            .as_ref()
            .and_then(|s| s.draft.as_ref())
            .context("Edit snippets")?
            .editor
            .clone();
        field.update(cx, |e, cx| e.set_text("{", window, cx));
        w.finish_snippets(true, window, cx);
        ensure!(
            w.snippet_sheet
                .as_ref()
                .is_some_and(|s| !s.error.is_empty() && s.draft.is_some()),
            "Lost invalid JSON"
        );
        let oversized = serde_json::json!({"deep":{"body":"$1".repeat(129)}}).to_string();
        field.update(cx, |e, cx| e.set_text(oversized, window, cx));
        w.finish_snippets(true, window, cx);
        ensure!(
            w.snippet_sheet
                .as_ref()
                .is_some_and(|s| s.error.contains("128") && s.draft.is_some()),
            "Oversized fields"
        );
        field.update(cx, |e, cx| e.set_text(json, window, cx));
        w.finish_snippets(true, window, cx);
        let sheet = w.snippet_sheet.as_ref().context("Library")?;
        ensure!(
            sheet.draft.is_none() && sheet.error.is_empty(),
            "Save snippets {}",
            sheet.error
        );
        ensure!(sheet.scope == "typescript", "Scope {}", sheet.scope);
        w.edit_snippets(true, window, cx);
        let field = w
            .snippet_sheet
            .as_ref()
            .and_then(|s| s.draft.as_ref())
            .context("Global snippets")?
            .editor
            .clone();
        field.update(cx, |e, cx| {
            e.set_text(
                r#"{"Note":{"prefix":"note","body":["// ${1:TODO}$0"]}}"#,
                window,
                cx,
            )
        });
        w.finish_snippets(true, window, cx);
        let other = snippets::Library::default();
        other.load("typescript")?;
        other.load("rust")?;
        ensure!(
            other.entries("typescript").len() == 3 && other.entries("rust").len() == 1,
            "Snippet scope leak"
        );
        cx.notify();
        Ok(())
    })??;
    if std::env::var_os("ZED_IOS_SNIPPET_CAPTURE").is_some() {
        eprintln!("ZED_IOS_SNIPPET_VISIBLE");
        cx.background_executor()
            .timer(std::time::Duration::from_secs(3))
            .await;
    }
    view.update_in(cx, |w, window, cx| {
        w.close_snippets(window, cx);
        window.request_virtual_keyboard();
    })?;
    wait_responder(&commands, editor.entity_id(), true, cx).await?;
    view.update_in(cx, |w, window, cx| {
        for key in ["d", "e", "c"] {
            w.edit(key, window, cx);
        }
        editor.update(cx, |e, cx| e.finalize_last_transaction(cx));
    })?;
    completion_menu(view, &editor, "decl", cx).await?;
    commands.send(Command::Confirm)?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let text = editor.read(cx).text(cx);
        ensure!(
            text == "// 🍎\nconst nom = 42; " && editor.read(cx).in_snippet(),
            "Expanded {text:?}"
        );
        w.edit("prix", window, cx);
        let text = editor.read(cx).text(cx);
        ensure!(text == "// 🍎\nconst prix = 42; prix", "Linked {text:?}");
        Ok(())
    })??;
    cx.background_executor()
        .timer(std::time::Duration::from_millis(100))
        .await;
    commands.send(Command::NextPlaceholder)?;
    commands.send(Command::PreviousPlaceholder)?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        w.edit("total", window, cx);
        w.edit("⇥", window, cx);
        w.edit("17", window, cx);
        w.edit("⇥", window, cx);
        w.edit(";", window, cx);
        let text = editor.read(cx).text(cx);
        ensure!(
            text == "// 🍎\nconst total = 17; total;" && !editor.read(cx).in_snippet(),
            "Tabstop {text:?}"
        );
        editor.update(cx, |e, cx| {
            e.set_text("foo + foo", window, cx);
            e.set_selected_text_range(0..3, window, cx);
            e.finalize_last_transaction(cx);
        });
        w.command(view::PanelAction::Editor("SelectNext"), window, cx);
        Ok(())
    })??;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let item = w
            .snippets
            .entries("typescript")
            .into_iter()
            .find(|i| i.name == "Note")
            .context("Global note")?;
        w.show_snippets(window, cx);
        w.expand_snippet(&item, window, cx);
        let text = editor.read(cx).text(cx);
        ensure!(text == "// TODO + // TODO", "Multi {text:?}");
        w.edit("undo", window, cx);
        ensure!(editor.read(cx).text(cx) == "foo + foo", "Undo multi");
        editor.update(cx, |e, cx| {
            e.set_text("", window, cx);
            e.finalize_last_transaction(cx);
        });
        SEARCH_HIT.set(None);
        w.command(view::PanelAction::File("snippets"), window, cx);
        let sheet = w.snippet_sheet.as_ref().context("Filter snippets")?;
        sheet
            .filter
            .update(cx, |e, cx| e.set_text("NIV", window, cx));
        ensure!(
            w.snippets
                .filtered("typescript", "déclarer constante")
                .len()
                == 1
        );
        Ok(())
    })??;
    for _ in 0..100 {
        if SEARCH_HIT.get().is_some() {
            break;
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(10))
            .await;
    }
    let position = SEARCH_HIT.get().context("Snippet row missing")?;
    let (sent, received) = futures::channel::oneshot::channel();
    view.update_in(cx, |_, window, cx| {
        window.on_next_frame(move |window, cx| {
            tap(position, window, cx);
            assert!(sent.send(()).is_ok());
        });
        cx.notify();
    })?;
    received.await?;
    ensure!(
        editor.read_with(cx, |e, cx| e.text(cx)) == "log.info()",
        "Choice insertion"
    );
    ensure!(
        editor.read_with(cx, |e, _| e.has_visible_completions_menu()),
        "No initial choice menu"
    );
    wait_responder(&commands, editor.entity_id(), true, cx).await?;
    completion_menu(view, &editor, "warn", cx).await?;
    commands.send(Command::Next)?;
    commands.send(Command::Confirm)?;
    let text = editor.read_with(cx, |e, cx| e.text(cx));
    ensure!(text == "log.warn()", "Choice {text:?}");
    view.update_in(cx, close_completion_file)??;
    ensure!(std::fs::read_to_string(directory.join(path))? == source);
    let path = ".zed/snippets/typescript.json";
    std::fs::create_dir_all(directory.join(".zed/snippets"))?;
    std::fs::write(directory.join(path), r#"{"Projet":{"body":"local"}}"#)?;
    open_completion_file(view, path, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        w.show_snippets(window, cx);
        w.toggle_project_snippets(cx);
        ensure!(
            w.snippets.entries("typescript").len() == 4 && w.snippets.entries("rust").len() == 1,
            "Project activation"
        );
        w.toggle_project_snippets(cx);
        ensure!(
            w.snippets.entries("typescript").len() == 3,
            "Project removal"
        );
        w.close_snippets(window, cx);
        close_completion_file(w, window, cx)?;
        w.snippets = previous;
        Ok(())
    })??;
    for name in ["typescript.json", "snippets.json"] {
        std::fs::remove_file(snippets::directory().join(name))?;
    }
    std::fs::remove_dir(snippets::directory())?;
    eprintln!(
        "ZED_IOS_SNIPPET_OK JSONC · language · global · project · reload · prefix · linked · tab · backtab · filter · touch · choice · multicursor · undo"
    );
    Ok(())
}

async fn blame_buttons(
    view: &gpui::WeakEntity<Workspace>,
    path: &str,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    view.update(cx, |w, cx| {
        w.panel = Panel::Files;
        w.sidebar = false;
        w.compact_panel = false;
        w.git_report = None;
        cx.notify();
    })?;
    let (editor, _) = open_completion_file(view, path, cx).await?;
    BLAME_POINT.set(None);
    view.update_in(cx, |_, window, cx| {
        editor.update(cx, |e, cx| e.set_selected_text_range(0..0, window, cx));
        window.dispatch_action(Box::new(git::Blame), cx);
    })?;
    for _ in 0..800 {
        if BLAME_POINT.get().is_some() {
            break;
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(10))
            .await;
    }
    let notice = view.read_with(cx, |w, _| w.notice.clone())?;
    ensure!(BLAME_POINT.get().is_some(), "Gutter missing {notice}");
    let original = view.update_in(cx, |_, window, cx| -> Result<_> {
        let row = editor
            .update(cx, |e, cx| e.buffer_blame_at_cursor(cx))
            .context("First row")?;
        ensure!(row.summary.as_deref() == Some("Adopter le thème sombre"));
        window.dispatch_action(Box::new(editor::actions::ToggleGitBlameInline), cx);
        Ok(row.sha)
    })??;
    for _ in 0..300 {
        if view.update(cx, |_, cx| {
            editor.update(cx, |e, cx| {
                e.active_git_blame_entry(cx)
                    .is_some_and(|e| e.sha == original)
            })
        })? {
            break;
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(10))
            .await;
    }
    view.update_in(cx, |_, window, cx| -> Result<()> {
        editor.update(cx, |e, cx| {
            ensure!(
                e.active_git_blame_entry(cx)
                    .is_some_and(|e| e.sha == original)
                    && e.show_git_blame_gutter(),
                "Inline blame missing"
            );
            e.replace_text_in_range(None, "// 🦀\n", window, cx);
            e.finalize_last_transaction(cx);
            e.set_selected_text_range(0..0, window, cx);
            ensure!(
                e.buffer_blame_at_cursor(cx).is_none(),
                "Draft inherited author"
            );
            e.set_selected_text_range(6..6, window, cx);
            ensure!(
                e.buffer_blame_at_cursor(cx)
                    .is_some_and(|e| e.sha == original),
                "Lost shifted attribution"
            );
            Ok(())
        })
    })??;
    cx.background_executor()
        .timer(std::time::Duration::from_millis(480))
        .await;
    view.update_in(cx, |w, window, cx| {
        w.edit("undo", window, cx);
        editor.update(cx, |e, cx| e.set_selected_text_range(0..0, window, cx));
        window.dismiss_virtual_keyboard();
    })?;
    BLAME_POINT.set(None);
    for _ in 0..350 {
        if BLAME_POINT.get().is_some()
            && view.update(cx, |_, cx| {
                editor.update(cx, |e, cx| {
                    e.buffer_blame_at_cursor(cx)
                        .is_some_and(|e| e.sha == original)
                })
            })?
        {
            break;
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(10))
            .await;
    }
    if std::env::var_os("ZED_IOS_BLAME_CAPTURE").is_some() {
        eprintln!("ZED_IOS_BLAME_VISIBLE");
        cx.background_executor()
            .timer(std::time::Duration::from_secs(3))
            .await;
    }
    let point = BLAME_POINT.get().context("No first line after undo")?;
    let (tx, rx) = futures::channel::oneshot::channel();
    view.update_in(cx, |_, window, cx| {
        window.on_next_frame(move |window, cx| {
            tap(point, window, cx);
            let _ = tx.send(());
        });
        cx.notify();
    })?;
    rx.await?;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let page = w
            .git_report
            .as_ref()
            .and_then(|r| r.log.as_ref())
            .context("Gutter tap did not open commit")?;
        ensure!(
            page.query.selected == Some(original.to_string())
                && page
                    .detail
                    .as_ref()
                    .is_some_and(|d| d.files[0].path == path)
        );
        w.panel = Panel::Files;
        w.compact_panel = false;
        w.sidebar = false;
        w.blame_action(blame::Action::Gutter, window, cx);
        w.blame_action(blame::Action::Inline, window, cx);
        ensure!(editor.read(cx).blame().is_none());
        close_completion_file(w, window, cx)
    })??;
    eprintln!(
        "ZED_IOS_BLAME_TOUCH_OK GPUI · gutter · inline · draft · shift · undo · commit · dismiss"
    );
    Ok(())
}

#[path="exchange_smoke.rs"]
pub(super) mod exchange_smoke;
#[path="selector_smoke.rs"]
pub(super) mod selector_smoke;
#[path="stash_smoke.rs"]
pub(super) mod stash_smoke;
#[path="git_graph_smoke.rs"]
pub(super) mod git_graph_smoke;
#[path="git_review_smoke.rs"]
pub(super) mod git_review_smoke;
#[path="git_tabs_smoke.rs"]
pub(super) mod git_tabs_smoke;
#[path="git_documents_smoke.rs"]
pub(super) mod git_documents_smoke;
#[path="comparison_smoke.rs"]
pub(super) mod comparison_smoke;

async fn branch_buttons(
    view: &gpui::WeakEntity<Workspace>,
    path: &str,
    work: &str,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    view.update(cx, |w, cx| {
        w.panel = Panel::Files;
        w.compact_panel = false;
        w.sidebar = false;
        w.git_report = None;
        cx.notify();
    })?;
    let (editor, _) = open_completion_file(view, path, cx).await?;
    BRANCH_POINT.set(None);
    view.update_in(cx, |_, window, cx| {
        editor.update(cx, |e, cx| e.set_selected_text_range(3..5, window, cx));
        window.dispatch_action(Box::new(zed_actions::git::Switch), cx);
    })?;
    for _ in 0..600 {
        if BRANCH_POINT.get().is_some() {
            break;
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(10))
            .await;
    }
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let r = w
            .git_report
            .as_ref()
            .with_context(|| format!("Branch picker missing {}", w.git_error))?;
        ensure!(r.branch == "duo/theme" && r.picker.as_ref().is_some_and(|p| p.entries.len() == 3));
        ensure!(editor.read(cx).text(cx).contains("20;"));
        w.present(Form::BranchFilter, window, cx);
        w.input.update(cx, |e, cx| e.set_text("MAI", window, cx));
        w.submit(window, cx);
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    view.update(cx, |w, cx| -> Result<()> {
        let page = w
            .git_report
            .as_ref()
            .and_then(|r| r.picker.as_ref())
            .context("Branch filter")?;
        ensure!(page.entries.len() == 1 && page.entries[0].name == "main");
        BRANCH_POINT.set(None);
        w.run_git(GitCommand::Branches(Default::default()), cx);
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    for _ in 0..300 {
        if BRANCH_POINT.get().is_some() {
            break;
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(10))
            .await;
    }
    if std::env::var_os("ZED_IOS_BRANCH_CAPTURE").is_some() {
        eprintln!("ZED_IOS_BRANCH_VISIBLE");
        cx.background_executor()
            .timer(std::time::Duration::from_secs(3))
            .await;
    }
    let point = BRANCH_POINT.get().context("No main branch target")?;
    let (sent, received) = futures::channel::oneshot::channel();
    view.update_in(cx, |_, window, cx| {
        window.on_next_frame(move |window, cx| {
            tap(point, window, cx);
            let _ = sent.send(());
        });
        cx.notify();
    })?;
    received.await?;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(
            w.git_report.as_ref().is_some_and(|r| r.branch == "main"),
            "Switch failed {} {}",
            w.notice,
            w.git_error
        );
        ensure!(
            w.tabs.len() == 1
                && w.tabs[0].path == path
                && w.tabs[0].editor.read(cx).text(cx) == work
                && !w.tabs[0].dirty,
            "Stale tab"
        );
        ensure!(
            w.tabs[0].editor.update(cx, |e, cx| e
                .selected_text_range(false, window, cx)
                .map(|s| s.range))
                == Some(3..5),
            "Lost selection"
        );
        w.run_git(
            GitCommand::Branches(source_control::branches::Query {
                scope: source_control::branches::Scope::Remote,
                ..Default::default()
            }),
            cx,
        );
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let item = w
            .git_report
            .as_ref()
            .and_then(|r| r.picker.as_ref())
            .and_then(|p| p.entries.first())
            .context("remote")?;
        ensure!(item.remote && item.name == "origin/feature");
        w.present(
            Form::TrackBranch(item.name.clone(), item.tip.clone()),
            window,
            cx,
        );
        ensure!(w.input.read(cx).text(cx) == "feature");
        w.submit(window, cx);
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let report = w
            .git_report
            .as_ref()
            .with_context(|| format!("track: {}", w.git_error))?;
        let item = report
            .picker
            .as_ref()
            .and_then(|p| p.entries.first())
            .context("upstream")?;
        ensure!(
            report.branch == "main"
                && !item.remote
                && item.name == "feature"
                && item.upstream.as_deref() == Some("origin/feature")
        );
        w.present(
            Form::RenameBranch(item.name.clone(), item.tip.clone()),
            window,
            cx,
        );
        w.input
            .update(cx, |e, cx| e.set_text("duo review", window, cx));
        w.submit(window, cx);
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    view.read_with(cx,|w,_|->Result<()>{
        ensure!(w.git_report.as_ref().is_some_and(|r|r.branch=="main" && r.branches.iter().any(|b|b=="duo-review")),"rename: {}",w.git_error);
        Ok(())
    })??;
    if let Some(base) = smoke::sync_fixture()? {
        sync_buttons(view, base, cx).await?;
    }
    view.update_in(cx, |w, window, cx| close_completion_file(w, window, cx))??;
    eprintln!(
        "ZED_IOS_BRANCH_TOUCH_OK Switch · filter · main · reload · selection · upstream · rename"
    );
    Ok(())
}

thread_local! {
    static SYNC_POINT:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
}
pub(super) fn locate_sync(d: gpui::Div, i: usize, j: usize) -> gpui::Div {
    if i == 0 && j == 0 && std::env::var_os("ZED_IOS_SMOKE").is_some() {
        d.on_children_prepainted(|bounds, _, _| {
            if let Some(b) = bounds.first() {
                SYNC_POINT.set(Some(b.center()));
            }
        })
    } else {
        d
    }
}

async fn sync_buttons(
    view: &gpui::WeakEntity<Workspace>,
    base: String,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    dispatch_editor_action(view, zed_actions::git::CreateRemote, cx).await?;
    for _ in 0..400 {
        if view.read_with(cx, |w, _| matches!(w.form, Some(Form::RemoteName)))? {
            break;
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(10))
            .await;
    }
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(
            matches!(w.form, Some(Form::RemoteName)),
            "Missing CreateRemote · {} · {} · busy={} · focus={}",
            w.notice,
            w.git_error,
            w.busy,
            w.accepts_editor_commands(window, cx)
        );
        w.input.update(cx, |e, cx| e.set_text("duo", window, cx));
        w.submit(window, cx);
        w.input
            .update(cx, |e, cx| e.set_text(format!("{base}/ui.git"), window, cx));
        w.submit(window, cx);
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let r = w
            .git_report
            .as_ref()
            .with_context(|| format!("remote add {}", w.git_error))?;
        let d = r.sync.as_ref().context("missing remote panel")?.remotes[0].clone();
        ensure!(d.name == "duo");
        w.present(
            Form::GitTransfer(SyncMode::Push, d, r.revision.clone()),
            window,
            cx,
        );
        w.input
            .update(cx, |e, cx| e.set_text("duo:fixture", window, cx));
        w.submit_return(window, cx);
        ensure!(!w.busy && w.form.is_some(), "Keyboard sent commit");
        w.submit(window, cx);
        ensure!(w.input.read(cx).text(cx).is_empty(), "Secret retained");
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    SYNC_POINT.set(None);
    view.update(cx, |w, cx| -> Result<()> {
        let state = w
            .git_report
            .as_ref()
            .and_then(|r| r.sync.as_ref())
            .context("push state")?;
        ensure!(
            state.notice.starts_with("Publié"),
            "Push failed: {}",
            w.notice
        );
        cx.notify();
        Ok(())
    })??;
    tap_control(view, &SYNC_POINT, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(
            matches!(w.form, Some(Form::GitTransfer(SyncMode::Fetch, ..))),
            "Fetch tap"
        );
        w.input
            .update(cx, |e, cx| e.set_text("duo:fixture", window, cx));
        w.submit(window, cx);
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    view.read_with(cx, |w, cx| -> Result<()> {
        let state = w
            .git_report
            .as_ref()
            .and_then(|r| r.sync.as_ref())
            .context("fetch state")?;
        ensure!(
            state.remotes[0].behind == Some(1)
                && w.tabs[0].editor.read(cx).text(cx).contains("40;"),
            "Fetch changed file or stale: {}",
            w.notice
        );
        Ok(())
    })??;
    if std::env::var_os("ZED_IOS_SYNC_CAPTURE").is_some() {
        eprintln!("ZED_IOS_SYNC_VISIBLE");
        cx.background_executor()
            .timer(std::time::Duration::from_secs(3))
            .await;
    }
    view.update_in(cx, |w, window, cx| {
        let r = w.git_report.as_ref().unwrap();
        let d = r.sync.as_ref().unwrap().remotes[0].clone();
        w.present(
            Form::GitTransfer(SyncMode::Pull, d, r.revision.clone()),
            window,
            cx,
        );
        w.input
            .update(cx, |e, cx| e.set_text("duo:fixture", window, cx));
        w.submit(window, cx);
    })?;
    wait_for_storage(view, cx).await?;
    view.read_with(cx, |w, cx| -> Result<()> {
        ensure!(
            w.tabs[0].editor.read(cx).text(cx) == "const LIMIT: usize = 55;\n" && !w.tabs[0].dirty,
            "Pull failed: {}",
            w.notice
        );
        Ok(())
    })??;
    eprintln!("ZED_IOS_SYNC_TOUCH_OK CreateRemote · confirm push · fetch · behind · pull · reload");
    Ok(())
}

async fn dispatch_editor_action(
    view: &gpui::WeakEntity<Workspace>,
    action: impl gpui::Action + Clone,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    view.update_in(cx, |w, window, cx| {
        w.compact_panel = false;
        w.sidebar = false;
        w.panel = Panel::Files;
        w.focus(window, cx);
        cx.notify();
    })?;
    // The compact Git panel replaces the editor. Dispatch only once GPUI
    // has restored its focus node in the rendered frame.
    for _ in 0..300 {
        if view.update_in(cx, |w, window, cx| {
            let focus = w.tabs[w.active].editor.focus_handle(cx);
            if window.is_action_available_in(&action, &focus, cx) && focus.is_focused(window) {
                window.dispatch_action(Box::new(action.clone()), cx);
                true
            } else {
                false
            }
        })? {
            return Ok(());
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(10))
            .await;
    }
    anyhow::bail!("Editor action unavailable")
}

async fn tap_control(
    view: &gpui::WeakEntity<Workspace>,
    target: &'static std::thread::LocalKey<std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>>,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    for _ in 0..300 {
        if target.get().is_some() {
            break;
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(10))
            .await;
    }
    let point = target.get().context("Touch target")?;
    let (tx, rx) = futures::channel::oneshot::channel();
    view.update_in(cx, |_, window, cx| {
        window.on_next_frame(move |window, cx| {
            tap(point, window, cx);
            let _ = tx.send(());
        });
        cx.notify();
    })?;
    rx.await?;
    Ok(())
}

thread_local! {
    static CLONE_POINT:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
}

pub(super) fn locate_clone(d: gpui::Div) -> gpui::Div {
    d.on_children_prepainted(|bounds, _, _| {
        CLONE_POINT.set(bounds.first().map(|b| b.center()));
    })
}

async fn clone_buttons(
    view: &gpui::WeakEntity<Workspace>,
    project: &Project,
    base: &str,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    let path = storage::projects().join(project.name()).join("a.txt");
    let original = std::fs::read(&path)?;
    open_completion_file(view, "a.txt", cx).await?;
    dispatch_editor_action(view, git::Clone, cx).await?;
    for _ in 0..300 {
        if view.read_with(cx, |w, _| matches!(w.form, Some(Form::CloneUrl)))? {
            break;
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(10))
            .await;
    }
    CLONE_POINT.set(None);
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(
            matches!(w.form, Some(Form::CloneUrl)),
            "Missing Clone · {}",
            w.notice
        );
        w.dismiss(window, cx);
        window.dismiss_virtual_keyboard();
        w.panel = Panel::Projects;
        w.sidebar = true;
        w.compact_panel = true;
        cx.notify();
        Ok(())
    })??;
    tap_control(view, &CLONE_POINT, cx).await?;
    let name = format!("Atelier-{}", &uuid::Uuid::new_v4().to_string()[..6]);
    let destination = storage::projects().join(&name);
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(matches!(w.form, Some(Form::CloneUrl)), "Cloner tap");
        w.input.update(cx, |e, cx| {
            e.set_text(format!("{base}/private.git"), window, cx)
        });
        w.apply(window, cx)?;
        ensure!(w.input.read(cx).text(cx) == "private");
        w.input
            .update(cx, |e, cx| e.set_text(project.name(), window, cx));
        ensure!(w.apply(window, cx).is_err(), "Existing name accepted");
        w.input
            .update(cx, |e, cx| e.set_text(name.clone(), window, cx));
        w.apply(window, cx)?;
        ensure!(matches!(w.form, Some(Form::CloneConfirm(..))));
        window.dismiss_virtual_keyboard();
        Ok(())
    })??;
    if std::env::var_os("ZED_IOS_CLONE_CAPTURE").is_some() {
        eprintln!("ZED_IOS_CLONE_VISIBLE");
        cx.background_executor()
            .timer(std::time::Duration::from_secs(3))
            .await;
    }
    view.update_in(cx, |w, window, cx| -> Result<()> {
        w.input
            .update(cx, |e, cx| e.set_text("duo:wrong", window, cx));
        w.apply(window, cx)?;
        ensure!(w.busy && w.input.read(cx).text(cx).is_empty());
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(
            w.error
                && matches!(w.form, Some(Form::CloneConfirm(..)))
                && w.input.read(cx).text(cx).is_empty(),
            "Retry · {}",
            w.notice
        );
        ensure!(w.project.as_ref() == Some(project) && !destination.exists());
        w.input
            .update(cx, |e, cx| e.set_text("duo:fixture", window, cx));
        w.apply(window, cx)?;
        ensure!(w.cloning.as_ref().is_some_and(|p| p.cancel()));
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(!w.error && w.notice == "Clonage annulé" && !destination.exists());
        w.begin_clone(window, cx);
        w.input.update(cx, |e, cx| {
            e.set_text(format!("{base}/private.git"), window, cx)
        });
        w.apply(window, cx)?;
        w.input
            .update(cx, |e, cx| e.set_text(name.clone(), window, cx));
        w.apply(window, cx)?;
        w.input
            .update(cx, |e, cx| e.set_text("duo:fixture", window, cx));
        w.apply(window, cx)?;
        ensure!(w.busy && w.input.read(cx).text(cx).is_empty());
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        ensure!(
            w.project.as_ref().is_some_and(|p| p.name() == name) && w.tabs.is_empty(),
            "Project not opened · {}",
            w.notice
        );
        ensure!(
            w.entries.iter().any(|e| e.name == "src" && e.folder)
                && w.entries.iter().any(|e| e.name == "README.md")
        );
        Ok(())
    })??;
    let report = storage::git(
        &Project::local(name.clone()),
        source_control::Request {
            command: GitCommand::Status,
            revision: String::new(),
        },
    )?;
    ensure!(report.branch == "release/duo" && report.files.is_empty() && report.history.len() == 2);
    let (editor, _) = open_completion_file(view, "src/demo.rs", cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(!w.tabs[0].dirty && editor.read(cx).text(cx) == "fn main() { /* duo */ }\n");
        close_completion_file(w, window, cx)?;
        w.open_project(project.clone(), window, cx);
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.project.as_ref() == Some(project))?
            && std::fs::read(path)? == original
    );
    std::fs::remove_dir_all(destination)?;
    view.update(cx, |w, cx| w.refresh_projects(cx))?;
    eprintln!(
        "ZED_IOS_CLONE_TOUCH_OK git::Clone · Projects · collision · auth · cancel · retry · release/duo · clean editor"
    );
    Ok(())
}

thread_local! {
    static ADD_ALL: std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
    static RESET_ALL: std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
}
pub(super) fn locate_index(d: gpui::Div, staged: bool) -> gpui::Div {
    d.on_children_prepainted(move |bounds, _, _| {
        let target = if staged { &RESET_ALL } else { &ADD_ALL };
        target.set(bounds.first().map(|b| b.center()));
    })
}

thread_local! {
    static DIFF_SIDE:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
}
pub(super) fn locate_index_side(d: gpui::Div) -> gpui::Div {
    d.on_children_prepainted(|bounds, _, _| DIFF_SIDE.set(bounds.first().map(|b| b.center())))
}

async fn wait_for_index(
    view: &gpui::WeakEntity<Workspace>,
    (staged, total): (usize, usize),
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    for _ in 0..400 {
        if view.read_with(cx, |w, _| w.panel == Panel::Git)? {
            break;
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(10))
            .await;
    }
    wait_for_storage(view, cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        ensure!(w.panel == Panel::Git, "Git shortcut failed · {}", w.notice);
        let report = w
            .git_report
            .as_ref()
            .with_context(|| format!("Git · {} · {}", w.git_error, w.notice))?;
        ensure!(
            report.files.len() == total
                && report.files.iter().filter(|f| f.staged).count() == staged,
            "Expected {staged} indexed files · {}",
            w.notice
        );
        Ok(())
    })??;
    Ok(())
}

async fn index_key(
    view: &gpui::WeakEntity<Workspace>,
    key: &'static str,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    let (tx, rx) = futures::channel::oneshot::channel();
    view.update_in(cx, |w, window, cx| {
        w.panel = Panel::Files;
        w.sidebar = false;
        w.compact_panel = false;
        w.focus(window, cx);
        window.on_next_frame(move |window, _| {
            window.on_next_frame(move |window, cx| {
                let _ =
                    tx.send(window.dispatch_keystroke(gpui::Keystroke::parse(key).unwrap(), cx));
            });
            window.refresh();
        });
        cx.notify();
    })?;
    ensure!(rx.await?, "Unbound {key}");
    Ok(())
}

async fn index_buttons(
    view: &gpui::WeakEntity<Workspace>,
    directory: &std::path::Path,
    path: &str,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    let readme = directory.join("README.md");
    std::fs::write(&readme, "# Duo")?;
    let project = view
        .read_with(cx, |w, _| w.project.clone())?
        .context("Missing repository")?;
    let run =
        |command, revision| storage::git(&project, source_control::Request { command, revision });
    let status = run(GitCommand::Status, String::new())?;
    run(GitCommand::Stage("README.md".into()), status.revision)?;
    let extra = directory.join("colors.json");
    std::fs::write(&extra, "{\"mode\":\"dark\"}\n")?;
    let original = std::fs::read(directory.join(path))?;
    view.update(cx, |w, cx| {
        w.panel = Panel::Files;
        w.compact_panel = false;
        w.sidebar = false;
        cx.notify();
    })?;
    open_completion_file(view, path, cx).await?;
    index_key(view, "cmd-y", cx).await?;
    wait_for_index(view, (2, 3), cx).await?;
    // The staged version and the worktree must be independently reviewable.
    std::fs::write(
        directory.join(path),
        [original.as_slice(), b"// saved later\n"].concat(),
    )?;
    view.update(cx, |w, cx| w.run_git(GitCommand::Status, cx))?;
    wait_for_index(view, (2, 4), cx).await?;
    if std::env::var_os("ZED_IOS_INDEX_CAPTURE").is_some() {
        eprintln!("ZED_IOS_INDEX_VISIBLE");
        cx.background_executor()
            .timer(std::time::Duration::from_secs(3))
            .await;
    }
    DIFF_SIDE.set(None);
    dispatch_editor_action(view, git::OpenFileDiff, cx).await?;
    wait_for_index(view, (2, 4), cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w
            .git_report
            .as_ref()
            .and_then(|r| r.review.as_ref())
            .is_some_and(|r| !r.staged
                && r.blocks.len() == 1
                && r.blocks[0].text.contains("saved later")))?,
        "Missing worktree diff"
    );
    tap_control(view, &DIFF_SIDE, cx).await?;
    wait_for_index(view, (2, 4), cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w
            .git_report
            .as_ref()
            .and_then(|r| r.review.as_ref())
            .is_some_and(|r| r.staged && r.path == path && r.blocks.len() == 2))?,
        "Wrong diff"
    );
    std::fs::write(directory.join(path), &original)?;
    ADD_ALL.set(None);
    index_key(view, "cmd-shift-y", cx).await?;
    wait_for_index(view, (1, 3), cx).await?;
    RESET_ALL.set(None);
    tap_control(view, &ADD_ALL, cx).await?;
    wait_for_index(view, (3, 3), cx).await?;
    tap_control(view, &RESET_ALL, cx).await?;
    wait_for_index(view, (0, 3), cx).await?;
    index_key(view, "cmd-ctrl-y", cx).await?;
    wait_for_index(view, (3, 3), cx).await?;
    index_key(view, "cmd-ctrl-shift-y", cx).await?;
    wait_for_index(view, (0, 3), cx).await?;
    view.update_in(cx, |w, window, cx| {
        w.compact_panel = false;
        w.panel = Panel::Files;
        w.focus(window, cx);
        w.edit("draft", window, cx);
        cx.notify();
    })?;
    for _ in 0..300 {
        if view.read_with(cx, |w, _| w.tabs[0].dirty)? {
            break;
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(10))
            .await;
    }
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(w.tabs[0].dirty, "Missing draft");
        w.command(view::PanelAction::File("stage-all"), window, cx);
        ensure!(
            !w.busy
                && !w.compact_panel
                && w.panel == Panel::Files
                && w.error
                && w.notice.contains("brouillons"),
            "Dirty editor not blocked"
        );
        close_completion_file(w, window, cx)
    })??;
    ensure!(std::fs::read(directory.join(path))? == original);
    ensure!(std::fs::read_to_string(&extra)? == "{\"mode\":\"dark\"}\n");
    std::fs::remove_file(extra)?;
    std::fs::remove_file(readme)?;
    eprintln!(
        "ZED_IOS_GIT_INDEX_TOUCH_OK GPUI · StageFile · OpenFileDiff · UnstageFile · StageAll · UnstageAll · 4 keys · diff switch · dirty blocked"
    );
    Ok(())
}

thread_local! {
    static HISTORY_POINT:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
    static THREAD_POINT:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
}
pub(super) fn locate_history(d: gpui::Div) -> gpui::Div {
    d.on_children_prepainted(|bounds, _, _| HISTORY_POINT.set(bounds.first().map(|b| b.center())))
}
pub(super) fn locate_thread(d: gpui::Div, index: usize) -> gpui::Div {
    if index == 0 {
        d.on_children_prepainted(|bounds, _, _| {
            THREAD_POINT.set(bounds.first().map(|b| b.center()))
        })
    } else {
        d
    }
}

async fn wait_thread(
    view: &gpui::WeakEntity<Workspace>,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    for _ in 0..2500 {
        if view.read_with(cx, |w, _| {
            w.panel == Panel::Agent
                && w.tabs.get(w.active).is_some_and(|t| {
                    let s = &t.thread;
                    s.writing == 0
                        && s.pending.is_none()
                        && s.library.as_ref().is_none_or(|l| !l.loading)
                })
        })? {
            return view.read_with(cx, |w, _| -> Result<()> {
                let t = &w.tabs[w.active].thread;
                ensure!(
                    !t.failed && t.error.is_empty(),
                    "Agent save · {} {}",
                    w.notice,
                    t.error
                );
                if let Some(l) = &t.library {
                    ensure!(l.error.is_empty(), "Agent list {}", l.error);
                }
                Ok(())
            })?;
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(10))
            .await;
    }
    anyhow::bail!("Agent history timeout")
}

async fn thread_buttons(
    view: &gpui::WeakEntity<Workspace>,
    directory: &std::path::Path,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    let path = "calcul.py";
    let file = directory.join(path);
    std::fs::write(&file, "value = 9\n")?;
    open_completion_file(view, path, cx).await?;
    let old = view.update(cx, |w, _| {
        (
            w.settings.agent_endpoint.take(),
            w.settings.agent_model.take(),
        )
    })?;
    dispatch_editor_action(view, thread_history::NewThread, cx).await?;
    wait_thread(view, cx).await?;
    let real = std::env::var("ZED_IOS_MODEL_PORT").is_ok();
    let first = view.update(cx, |w, cx| -> Result<_> {
        let id = w.tabs[0].thread.record.id.clone();
        let prompt = "What is the numeric value of value? Answer with only the digit.";
        if real {
            ensure!(std::env::var("ZED_IOS_MODEL_PORT")? == "18517");
            w.ask_agent(prompt.into(), false, cx)?;
        } else {
            let scope = w.agent_scope()?;
            let tab = &mut w.tabs[0];
            tab.thread.namespace = Some(scope);
            tab.thread.record.push(path, prompt.into(), "9".into());
            w.save_thread(w.tabs[0].editor.entity_id(), cx);
        }
        Ok(id)
    })??;
    wait_thread(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let record = &w.tabs[0].thread.record;
        ensure!(record.turns.len() == 1 && record.turns[0].1.contains('9') && record.revision == 1);
        w.thread_command("thread-name", window, cx);
        ensure!(matches!(w.form, Some(Form::ThreadName(..))));
        w.input
            .update(cx, |e, cx| e.set_text("Vérifier le calcul", window, cx));
        w.apply(window, cx)
    })??;
    wait_thread(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(w.tabs[0].thread.record.title == "Vérifier le calcul");
        w.thread_command("thread-new", window, cx);
        let scope = w.agent_scope()?;
        let t = &mut w.tabs[0].thread;
        t.namespace = Some(scope);
        t.record.push(
            path,
            "Expliquer la fonction".into(),
            "Cette expression vaut 9.".into(),
        );
        for n in 1..6 {
            t.record
                .push(path, format!("Test {n}"), format!("Résultat {n}"));
        }
        ensure!(t.record.context().len() == 4 && t.record.context()[0].0 == "Test 2");
        w.save_thread(w.tabs[0].editor.entity_id(), cx);
        Ok(())
    })??;
    wait_thread(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        close_completion_file(w, window, cx)?;
        w.panel = Panel::Files;
        w.compact_panel = false;
        w.sidebar = false;
        Ok(())
    })??;
    open_completion_file(view, path, cx).await?;
    HISTORY_POINT.set(None);
    view.update_in(cx, |w, window, cx| {
        w.toggle(Panel::Agent, window, cx);
        window.dismiss_virtual_keyboard();
    })?;
    tap_control(view, &HISTORY_POINT, cx).await?;
    wait_thread(view, cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        let l = w.tabs[0].thread.library.as_ref().context("History tap")?;
        ensure!(
            l.rows.len() == 2 && l.rows[0].count == 6 && l.rows[1].id == first,
            "Lost thread after close"
        );
        Ok(())
    })??;
    if std::env::var_os("ZED_IOS_THREADS_CAPTURE").is_some() {
        eprintln!("ZED_IOS_THREADS_VISIBLE");
        cx.background_executor()
            .timer(std::time::Duration::from_secs(3))
            .await;
    }
    THREAD_POINT.set(None);
    view.update_in(cx, |w, window, cx| -> Result<()> {
        w.thread_command("thread-filter", window, cx);
        w.input
            .update(cx, |e, cx| e.set_text("VÉRIFIER", window, cx));
        w.apply(window, cx)?;
        window.dismiss_virtual_keyboard();
        Ok(())
    })??;
    wait_thread(view, cx).await?;
    ensure!(view.read_with(cx, |w, _| {
        w.tabs[0]
            .thread
            .library
            .as_ref()
            .is_some_and(|l| l.rows.len() == 1 && l.rows[0].id == first)
    })?);
    tap_control(view, &THREAD_POINT, cx).await?;
    wait_thread(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let t = &w.tabs[0].thread;
        ensure!(
            t.record.id == first
                && t.record.context()[0].1.contains('9')
                && t.attachments.is_empty()
                && t.proposal.is_none(),
            "Wrong thread"
        );
        w.thread_command("thread-archive", window, cx);
        Ok(())
    })??;
    wait_thread(view, cx).await?;
    view.update(cx, |w, cx| -> Result<()> {
        ensure!(w.tabs[0].thread.record.archived);
        w.browse_threads(
            crate::thread_store::Filter {
                archived: true,
                ..Default::default()
            },
            cx,
        );
        Ok(())
    })??;
    wait_thread(view, cx).await?;
    view.update(cx, |w, cx| -> Result<()> {
        let l = w.tabs[0].thread.library.as_ref().context("Archives")?;
        ensure!(l.rows.len() == 1 && l.rows[0].id == first);
        w.resume_thread(first.clone(), cx);
        Ok(())
    })??;
    wait_thread(view, cx).await?;
    view.update_in(cx, |w, window, cx| {
        w.thread_command("thread-archive", window, cx)
    })?;
    wait_thread(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(!w.tabs[0].thread.record.archived);
        w.thread_command("thread-delete", window, cx);
        w.submit_return(window, cx);
        ensure!(matches!(w.form, Some(Form::ThreadDelete(..))) && w.tabs[0].thread.writing == 0);
        w.dismiss(window, cx);
        ensure!(w.tabs[0].thread.record.id == first);
        w.thread_command("thread-delete", window, cx);
        w.apply(window, cx)
    })??;
    wait_thread(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(w.tabs[0].thread.record.turns.is_empty());
        w.thread_command("thread-private", window, cx);
        ensure!(w.tabs[0].thread.private);
        w.tabs[0]
            .thread
            .record
            .push(path, "privé".into(), "non persisté".into());
        w.save_thread(w.tabs[0].editor.entity_id(), cx);
        w.browse_threads(Default::default(), cx);
        Ok(())
    })??;
    wait_thread(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let l = w.tabs[0].thread.library.as_ref().context("After removal")?;
        ensure!(l.rows.len() == 1 && l.rows[0].count == 6);
        w.settings.agent_model = Some("other-model".into());
        w.browse_threads(Default::default(), cx);
        window.dismiss_virtual_keyboard();
        Ok(())
    })??;
    wait_thread(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(
            w.tabs[0]
                .thread
                .library
                .as_ref()
                .is_some_and(|l| l.rows.is_empty())
        );
        (w.settings.agent_endpoint, w.settings.agent_model) = old;
        close_completion_file(w, window, cx)?;
        w.panel = Panel::Files;
        w.compact_panel = false;
        w.sidebar = false;
        cx.notify();
        Ok(())
    })??;
    ensure!(std::fs::read_to_string(&file)? == "value = 9\n");
    std::fs::remove_file(file)?;
    eprintln!(
        "ZED_IOS_THREADS_OK rename · close · filter · tap · archive · restore · delete · private · model isolation · live={real}"
    );
    Ok(())
}

thread_local! {
    static RETRY_AGENT:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
    static STOP_AGENT:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
}
pub(super) fn locate_retry(d: gpui::Div) -> gpui::Div {
    d.on_children_prepainted(|bounds, _, _| RETRY_AGENT.set(bounds.first().map(|b| b.center())))
}
pub(super) fn locate_stop(d: gpui::Div) -> gpui::Div {
    d.on_children_prepainted(|bounds, _, _| STOP_AGENT.set(bounds.first().map(|b| b.center())))
}

async fn stream_buttons(
    view: &gpui::WeakEntity<Workspace>,
    directory: &std::path::Path,
    port: u16,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    use std::time::Duration;
    const QUESTION: &str = "Explique cette fonction";
    let path = "maths.py";
    let file = directory.join(path);
    let code = "def double(n):\n    return n * 2\n";
    std::fs::write(&file, code)?;
    let (editor, _) = open_completion_file(view, path, cx).await?;
    STOP_AGENT.set(None);
    let old = view.update_in(cx, |w, window, cx| -> Result<_> {
        let old = (
            w.settings
                .agent_endpoint
                .replace(format!("http://127.0.0.1:{port}/v1/chat/completions")),
            w.settings.agent_model.take(),
            w.settings.agent_buffered,
        );
        w.settings.agent_buffered = false;
        w.toggle(Panel::Agent, window, cx);
        window.dismiss_virtual_keyboard();
        w.ask_agent(QUESTION.into(), false, cx)?;
        Ok(old)
    })??;
    for _ in 0..400 {
        if view.read_with(cx, |w, _| {
            w.tabs[0]
                .thread
                .pending
                .as_ref()
                .is_none_or(|p| p.preview.contains("multiplié par deux"))
        })? {
            break;
        }
        cx.background_executor()
            .timer(Duration::from_millis(10))
            .await;
    }
    let old_id = view.read_with(cx, |w, _| -> Result<_> {
        let t = &w.tabs[0].thread;
        let p = t
            .pending
            .as_ref()
            .with_context(|| format!("No stream: {}", t.error))?;
        ensure!(p.preview.starts_with("La fonction") && p.preview.ends_with("par deux."));
        ensure!(t.record.turns.is_empty() && t.proposal.is_none());
        Ok(p.id)
    })??;
    if std::env::var_os("ZED_IOS_STREAM_CAPTURE").is_some() {
        eprintln!("ZED_IOS_STREAM_VISIBLE");
        cx.background_executor().timer(Duration::from_secs(3)).await;
    }
    RETRY_AGENT.set(None);
    tap_control(view, &STOP_AGENT, cx).await?;
    tap_control(view, &RETRY_AGENT, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let t = &w.tabs[0].thread;
        ensure!(t.pending.is_none() && t.record.turns.is_empty() && t.error == "Demande arrêtée");
        ensure!(
            matches!(w.form, Some(Form::Prompt(false))) && w.input.read(cx).text(cx) == QUESTION
        );
        ensure!(w.tabs[0].thread.pending.is_none());
        w.apply(window, cx)?;
        w.stop_agent(old_id, cx);
        ensure!(w.tabs[0].thread.pending.is_some());
        Ok(())
    })??;
    wait_thread(view, cx).await?;
    view.update(cx, |w, cx| -> Result<()> {
        let t = &w.tabs[0].thread;
        ensure!(t.record.turns == vec![(QUESTION.to_owned(), "Résultat confirmé 🔎".to_owned())]);
        let store =
            crate::thread_store::Store::open(&thread_history::database(), w.agent_scope()?)?;
        ensure!(store.get(&t.record.id)?.turns == t.record.turns);
        w.ask_agent("Change la fonction".into(), true, cx)
    })??;
    for _ in 0..400 {
        if view.read_with(cx, |w, _| w.tabs[0].thread.pending.is_none())? {
            break;
        }
        cx.background_executor()
            .timer(Duration::from_millis(10))
            .await;
    }
    view.update(cx, |w, cx| -> Result<()> {
        let t = &w.tabs[0].thread;
        ensure!(
            t.error == "Flux interrompu avant confirmation",
            "Interrupted edit: {}",
            t.error
        );
        ensure!(
            t.pending.is_none()
                && t.proposal.is_none()
                && t.retry.as_ref().is_some_and(|(_, edit)| *edit)
        );
        ensure!(t.record.turns.len() == 1 && editor.read(cx).text(cx) == code);
        w.ask_agent("En attente".into(), false, cx)
    })??;
    cx.background_executor()
        .timer(Duration::from_millis(450))
        .await;
    let (tx, rx) = futures::channel::oneshot::channel();
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let p = w.tabs[0]
            .thread
            .pending
            .as_ref()
            .context("Waiting for response")?;
        ensure!(p.bytes == 0);
        if w.wide_layout(window) {
            w.stop_agent(p.id, cx);
            let _ = tx.send(false);
        } else {
            ensure!(w.compact_panel);
            window.on_next_frame(move |window, cx| {
                window.dispatch_keystroke(gpui::Keystroke::parse("escape").unwrap(), cx);
                let _ = tx.send(true);
            });
            cx.notify();
        }
        Ok(())
    })??;
    let escape = rx.await?;
    view.update(cx, |w, cx| -> Result<()> {
        let t = &w.tabs[0].thread;
        ensure!(
            t.pending.is_none() && t.error == "Demande arrêtée",
            "Pending request did not cancel before headers"
        );
        w.settings.agent_buffered = true;
        w.ask_agent("Sans flux".into(), false, cx)
    })??;
    wait_thread(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let t = &w.tabs[0].thread;
        ensure!(t.record.turns.len() == 2 && t.record.turns[1].1 == "JSON OK" && t.retry.is_none());
        (
            w.settings.agent_endpoint,
            w.settings.agent_model,
            w.settings.agent_buffered,
        ) = old;
        close_completion_file(w, window, cx)?;
        w.panel = Panel::Files;
        w.sidebar = false;
        w.compact_panel = false;
        cx.notify();
        Ok(())
    })??;
    ensure!(std::fs::read_to_string(&file)? == code);
    std::fs::remove_file(file)?;
    eprintln!(
        "ZED_IOS_STREAM_OK SSE · live preview · stop · disconnect · retry tap · incomplete edit · pre-header cancel · Escape={escape} · JSON"
    );
    Ok(())
}

thread_local! {
    static EXPLORE_TOOL:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
}
pub(super) fn locate_explore(d: gpui::Div) -> gpui::Div {
    d.on_children_prepainted(|bounds, _, _| EXPLORE_TOOL.set(bounds.first().map(|b| b.center())))
}
thread_local! {
    static PREVIEW_TOOL:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
}
pub(super) fn locate_preview(d: gpui::Div) -> gpui::Div {
    d.on_children_prepainted(|bounds, _, _| PREVIEW_TOOL.set(bounds.first().map(|b| b.center())))
}
thread_local! {
    static SHARE_TOOL:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
}
pub(super) fn locate_share(d: gpui::Div) -> gpui::Div {
    d.on_children_prepainted(|bounds, _, _| SHARE_TOOL.set(bounds.first().map(|b| b.center())))
}
thread_local! {
    static REJECT_TOOL:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
}
pub(super) fn locate_reject(d: gpui::Div) -> gpui::Div {
    d.on_children_prepainted(|bounds, _, _| REJECT_TOOL.set(bounds.first().map(|b| b.center())))
}

async fn wait_access(
    view: &gpui::WeakEntity<Workspace>,
    ready: bool,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<(uuid::Uuid, String, String)> {
    for _ in 0..900 {
        if let Some(result) = view.read_with(cx, |w, _| -> Result<_> {
            let t = &w.tabs[w.active].thread;
            let p = t.pending.as_ref().with_context(|| {
                format!("Tool ended: {} · {} turns", t.error, t.record.turns.len())
            })?;
            if let Some(a) = &p.permission {
                use agent_access::State;
                let output = match &a.state {
                    State::Failed(reason) => anyhow::bail!("Tool: {reason}"),
                    State::Waiting if !ready => String::new(),
                    State::Ready { content, .. } if ready => content.clone(),
                    _ => return Ok(None),
                };
                return Ok(Some((a.id, a.query.path().to_owned(), output)));
            }
            Ok(None)
        })?? {
            return Ok(result);
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(10))
            .await;
    }
    anyhow::bail!("Tool authorization timeout")
}

async fn permission_key(
    view: &gpui::WeakEntity<Workspace>,
    key: &'static str,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    let (tx, rx) = futures::channel::oneshot::channel();
    view.update_in(cx, |_, window, cx| {
        window.on_next_frame(move |window, _| {
            window.on_next_frame(move |window, cx| {
                let _ =
                    tx.send(window.dispatch_keystroke(gpui::Keystroke::parse(key).unwrap(), cx));
            });
            window.refresh();
        });
        cx.notify();
    })?;
    ensure!(rx.await?, "Permission key unavailable {key}");
    Ok(())
}

async fn tool_buttons(
    view: &gpui::WeakEntity<Workspace>,
    directory: &std::path::Path,
    port: u16,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    let lib = directory.join("lib");
    std::fs::create_dir(&lib)?;
    std::fs::write(lib.join("a.py"), "SECRET\nvaleur = 42\nSECRET\n")?;
    std::fs::write(lib.join("private.py"), "SECRET\n")?;
    std::fs::write(lib.join(".env"), "SECRET\n")?;
    std::fs::write(directory.join("start.py"), "x = 2")?;
    std::fs::write(directory.join("demo.py"), "x = 7\n")?;
    open_completion_file(view, "start.py", cx).await?;
    EXPLORE_TOOL.set(None);
    PREVIEW_TOOL.set(None);
    let old = view.update_in(cx, |w, window, cx| {
        let old = (
            w.settings
                .agent_endpoint
                .replace(format!("http://127.0.0.1:{port}/v1/chat/completions")),
            w.settings.agent_model.take(),
            w.settings.agent_buffered,
        );
        w.settings.agent_buffered = false;
        w.toggle(Panel::Agent, window, cx);
        window.dismiss_virtual_keyboard();
        cx.notify();
        old
    })?;
    tap_control(view, &EXPLORE_TOOL, cx).await?;
    view.update(cx, |w, cx| -> Result<()> {
        ensure!(w.tabs[0].thread.explore && w.tabs[0].thread.menu.is_none());
        w.ask_agent("Explore lib".into(), false, cx)
    })??;
    let (first, path, _) = wait_access(view, false, cx).await?;
    ensure!(path == "lib");
    view.update(cx, |w, cx| w.decide_tool(first, true, cx))?;
    ensure!(wait_access(view, false, cx).await?.0 == first);
    SHARE_TOOL.set(None);
    tap_control(view, &PREVIEW_TOOL, cx).await?;
    ensure!(wait_access(view, true, cx).await?.2 == "a.py\nprivate.py\n");
    PREVIEW_TOOL.set(None);
    tap_control(view, &SHARE_TOOL, cx).await?;
    let (second, path, _) = wait_access(view, false, cx).await?;
    ensure!(path == "lib/a.py" && first != second);
    view.update(cx, |w, cx| w.decide_tool(first, false, cx))?;
    ensure!(wait_access(view, false, cx).await?.0 == second);
    tap_control(view, &PREVIEW_TOOL, cx).await?;
    ensure!(wait_access(view, true, cx).await?.2 == "     2\tvaleur = 42\n");
    std::fs::write(lib.join("a.py"), "MODIFIED\nMODIFIED\n")?;
    if std::env::var_os("ZED_IOS_TOOLS_CAPTURE").is_some() {
        eprintln!("ZED_IOS_TOOLS_VISIBLE");
        cx.background_executor()
            .timer(std::time::Duration::from_secs(3))
            .await;
    }
    permission_key(view, "cmd-y", cx).await?;
    ensure!(wait_access(view, false, cx).await?.1 == "lib/private.py");
    ACTIVITY_TOOL.set(None);
    permission_key(view, "cmd-alt-z", cx).await?;
    wait_thread(view, cx).await?;
    tap_control(view, &ACTIVITY_TOOL, cx).await?;
    view.update(cx, |w, _| -> Result<()> {
        let t = &w.tabs[0].thread;
        ensure!(
            t.show_activity
                && t.activity.len() == 3
                && t.activity[2].title.contains("Refusé")
                && t.activity[2].shared.is_none()
                && t.activity[1].shared.as_deref() == Some("     2\tvaleur = 42\n")
        );
        ensure!(
            t.record.turns == vec![("Explore lib".to_owned(), "Le résultat est 42.".to_owned())]
        );
        let store =
            crate::thread_store::Store::open(&thread_history::database(), w.agent_scope()?)?;
        ensure!(store.get(&t.record.id)?.turns == t.record.turns);
        Ok(())
    })??;
    eprintln!(
        "ZED_IOS_TOOLS_OK scope · preview · tap · stale · snapshot · AllowOnce · RejectOnce · SQLite"
    );
    if std::env::var_os("ZED_IOS_MODEL_PORT").is_some() {
        PREVIEW_TOOL.set(None);
        SHARE_TOOL.set(None);
        view.update(cx, |w, cx| -> Result<()> {
            w.settings.agent_endpoint = None;
            w.tabs[0].thread = Default::default();
            ensure!(!w.tabs[0].thread.explore);
            w.toggle_exploration(cx);
            w.ask_agent("Read demo.py".into(), false, cx)
        })??;
        ensure!(wait_access(view, false, cx).await?.1 == "demo.py");
        tap_control(view, &PREVIEW_TOOL, cx).await?;
        ensure!(wait_access(view, true, cx).await?.2 == "     1\tx = 7\n");
        tap_control(view, &SHARE_TOOL, cx).await?;
        wait_thread(view, cx).await?;
        ensure!(view.read_with(cx, |w, _| {
            w.tabs[0]
                .thread
                .record
                .turns
                .last()
                .is_some_and(|t| t.1.contains('7'))
        })?);
        eprintln!("ZED_IOS_TOOLS_MODEL_OK Qwen · read_file · preview · tap · answer");
    }
    test_tool_edit(view, directory, port, cx).await?;
    test_tool_search(view, directory, port, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        (
            w.settings.agent_endpoint,
            w.settings.agent_model,
            w.settings.agent_buffered,
        ) = old;
        close_completion_file(w, window, cx)?;
        w.panel = Panel::Files;
        w.sidebar = false;
        w.compact_panel = false;
        cx.notify();
        Ok(())
    })??;
    for name in [
        "lib/a.py",
        "lib/private.py",
        "lib/.env",
        "start.py",
        "demo.py",
    ] {
        std::fs::remove_file(directory.join(name))?;
    }
    std::fs::remove_dir(lib)?;
    Ok(())
}

thread_local! {
    static ACTIVITY_TOOL:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
}
pub(super) fn locate_activity(d: gpui::Div) -> gpui::Div {
    d.on_children_prepainted(|bounds, _, _| ACTIVITY_TOOL.set(bounds.first().map(|b| b.center())))
}

async fn test_tool_edit(
    view: &gpui::WeakEntity<Workspace>,
    directory: &std::path::Path,
    port: u16,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    view.update(cx, |w, cx| -> Result<()> {
        w.settings.agent_endpoint = Some(format!("http://127.0.0.1:{port}/v1/chat/completions"));
        w.settings.agent_buffered = true;
        w.tabs[0].thread = Default::default();
        w.ask_agent("Sans outils".into(), false, cx)
    })??;
    for _ in 0..400 {
        if view.read_with(cx, |w, _| w.tabs[0].thread.pending.is_none())? {
            break;
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(10))
            .await;
    }
    PREVIEW_TOOL.set(None);
    SHARE_TOOL.set(None);
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let t = &w.tabs[0].thread;
        ensure!(
            t.error.contains("désactivés") && t.pending.is_none() && t.record.turns.is_empty(),
            "Unrequested tool"
        );
        w.open_document("draft.py".into(), "factor = 6\n".to_owned(), window, cx);
        w.activate(0, window, cx);
        ensure!(w.tabs[0].path == "start.py");
        w.panel = Panel::Agent;
        w.compact_panel = true;
        w.sidebar = true;
        window.dismiss_virtual_keyboard();
        w.toggle_exploration(cx);
        w.ask_agent("Modifier avec draft.py".into(), true, cx)
    })??;
    ensure!(wait_access(view, false, cx).await?.1 == "draft.py");
    tap_control(view, &PREVIEW_TOOL, cx).await?;
    ensure!(wait_access(view, true, cx).await?.2 == "     1\tfactor = 6\n");
    tap_control(view, &SHARE_TOOL, cx).await?;
    let (reject_id, path, _) = wait_access(view, false, cx).await?;
    ensure!(path == "lib/private.py");
    // Discard the previous sheet's coordinates. The next response can
    // arrive before the first frame with the new event handlers.
    REJECT_TOOL.set(None);
    view.update(cx, |_, cx| cx.notify())?;
    tap_control(view, &REJECT_TOOL, cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        let t = &w.tabs[0].thread;
        ensure!(
            !t.pending
                .as_ref()
                .and_then(|p| p.permission.as_ref())
                .is_some_and(|a| a.id == reject_id),
            "Reject tap missed current tool"
        );
        ensure!(
            t.activity.len() == 2
                && t.activity[1].title.starts_with("Refusé")
                && t.activity[1].shared.is_none()
        );
        Ok(())
    })??;
    wait_thread(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let t = &w.tabs[0].thread;
        let id = t.proposal.as_ref().context("Tool edit missing")?.id;
        let editor = w.tabs[0].editor.clone();
        ensure!(editor.read(cx).text(cx) == "x = 2");
        w.apply_proposal(id, window, cx)?;
        ensure!(editor.read(cx).text(cx).trim() == "x = 12");
        ensure!(w.tabs[1].editor.read(cx).text(cx) == "factor = 6\n");
        editor.update(cx, |e, cx| e.undo(&Undo, window, cx));
        ensure!(editor.read(cx).text(cx) == "x = 2");
        Ok(())
    })??;
    wait_thread(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        w.close(1, window, cx);
        ensure!(w.tabs.len() == 1 && w.tabs[0].path == "start.py");
        Ok(())
    })??;
    ensure!(
        std::fs::read_to_string(directory.join("start.py"))? == "x = 2"
            && !directory.join("draft.py").exists()
    );
    eprintln!(
        "ZED_IOS_TOOLS_EDIT_OK JSON · disabled refused · open buffer · deny tap · proposal · apply · undo · disk unchanged"
    );
    Ok(())
}

thread_local! {
    static TOOL_HIT:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
}
pub(super) fn locate_tool_hit(d: gpui::Div) -> gpui::Div {
    d.on_children_prepainted(|bounds, _, _| TOOL_HIT.set(bounds.first().map(|b| b.center())))
}

async fn open_tool_preview(
    view: &gpui::WeakEntity<Workspace>,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<String> {
    let id = wait_access(view, false, cx).await?.0;
    PREVIEW_TOOL.set(None);
    view.update(cx, |_, cx| cx.notify())?;
    tap_control(view, &PREVIEW_TOOL, cx).await?;
    let (shown, _, text) = wait_access(view, true, cx).await?;
    ensure!(shown == id);
    SHARE_TOOL.set(None);
    view.update(cx, |_, cx| cx.notify())?;
    Ok(text)
}

async fn test_tool_search(
    view: &gpui::WeakEntity<Workspace>,
    directory: &std::path::Path,
    port: u16,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    let folder = directory.join("duo_test");
    std::fs::create_dir(&folder)?;
    let path = "duo_test/test_syntax.rs";
    let disk = "fn on_disk() { /* DISK_ONLY */ }\n";
    // Same nested function and row numbers as Zed's test_grep_function_body.
    let draft = r#"fn top_level_function() {
    println!("This is at the top level");
}

mod feature_module {
    pub mod nested_module {
        pub fn nested_function(
            first_arg: String,
            second_arg: i32,
        ) {
            println!("Function in nested module");
            println!("{first_arg}");
            println!("{second_arg}");
        }
    }
}
"#;
    let inputs = [
        ("test_syntax.rs", disk),
        ("info.txt", "DuoSample = 617\n"),
        (".gitignore", "skip.rs\n"),
        ("skip.rs", "IGNORE Function in nested module"),
        (".hidden.rs", "HIDDEN Function in nested module"),
        ("private.pem", "SECRET DuoSample"),
    ];
    for (name, content) in inputs {
        std::fs::write(folder.join(name), content)?;
    }
    view.update_in(cx, |w, window, cx| -> Result<()> {
        w.settings.agent_endpoint = Some(format!("http://127.0.0.1:{port}/v1/chat/completions"));
        w.settings.agent_buffered = false;
        w.tabs[0].thread = Default::default();
        w.open_document(path.to_owned(), disk.to_owned(), window, cx);
        w.tabs[1]
            .editor
            .update(cx, |e, cx| e.set_text(draft, window, cx));
        w.activate(0, window, cx);
        w.panel = Panel::Agent;
        w.compact_panel = true;
        w.sidebar = true;
        window.dismiss_virtual_keyboard();
        w.toggle_exploration(cx);
        w.ask_agent("Cherche dans duo_test".into(), false, cx)
    })??;
    let files = open_tool_preview(view, cx).await?;
    ensure!(
        files.lines().skip(1).eq(["duo_test/info.txt", path]),
        "Paths: {files}"
    );
    tap_control(view, &SHARE_TOOL, cx).await?;
    let snippet = open_tool_preview(view, cx).await?;
    ensure!(
        snippet.contains("nested_function")
            && snippet.contains("L10-14")
            && snippet.contains("Function in nested module")
            && !snippet.contains("DISK_ONLY"),
        "Source context: {snippet}"
    );
    if std::env::var_os("ZED_IOS_AGENT_SEARCH_CAPTURE").is_some() {
        eprintln!("ZED_IOS_AGENT_SEARCH_VISIBLE");
        cx.background_executor()
            .timer(std::time::Duration::from_secs(3))
            .await;
    }
    tap_control(view, &SHARE_TOOL, cx).await?;
    let private = open_tool_preview(view, cx).await?;
    ensure!(private.contains("DuoSample = 617") && !private.contains("SECRET"));
    ACTIVITY_TOOL.set(None);
    permission_key(view, "cmd-alt-z", cx).await?;
    wait_thread(view, cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        let t = &w.tabs[0].thread;
        ensure!(
            t.links.len() == 3
                && t.activity.len() == 3
                && t.activity[0].shared.as_ref() == Some(&files)
                && t.activity[1].shared.as_ref() == Some(&snippet)
                && t.activity[2].shared.is_none()
                && t.record.turns[0].1 == "Dans nested_function."
        );
        Ok(())
    })??;
    TOOL_HIT.set(None);
    tap_control(view, &ACTIVITY_TOOL, cx).await?;
    tap_control(view, &TOOL_HIT, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(w.active == 1 && w.tabs[1].path == path, "Tool link missed");
        let range = w.tabs[1]
            .editor
            .update(cx, |e, cx| e.selected_text_range(false, window, cx))
            .context("Tool result selection")?
            .range;
        ensure!(&draft[range] == "Function in nested module");
        w.tabs[1]
            .editor
            .update(cx, |e, cx| e.set_text(disk, window, cx));
        w.close(1, window, cx);
        if matches!(w.form, Some(Form::Close(..))) {
            w.discard(window, cx);
        }
        ensure!(w.tabs.len() == 1 && w.active == 0);
        Ok(())
    })??;
    ensure!(std::fs::read_to_string(directory.join(path))? == disk);
    eprintln!(
        "ZED_IOS_AGENT_SEARCH_OK find_path · grep · ignore · private · draft · syntax L10-14 · denied · touch link"
    );
    if std::env::var_os("ZED_IOS_MODEL_PORT").is_some() {
        view.update_in(cx, |w, window, cx| -> Result<()> {
            w.settings.agent_endpoint = None;
            w.tabs[0].thread = Default::default();
            w.panel = Panel::Agent;
            w.compact_panel = true;
            w.sidebar = true;
            window.dismiss_virtual_keyboard();
            w.toggle_exploration(cx);
            w.ask_agent("grep DuoSample".into(), false, cx)
        })??;
        let result = open_tool_preview(view, cx).await?;
        ensure!(
            result.contains("DuoSample = 617") && !result.contains("SECRET"),
            "Live search: {result}"
        );
        tap_control(view, &SHARE_TOOL, cx).await?;
        wait_thread(view, cx).await?;
        view.read_with(cx, |w, _| -> Result<()> {
            let t = &w.tabs[0].thread;
            ensure!(
                t.links.len() == 1
                    && t.links[0].path == "duo_test/info.txt"
                    && t.record.turns[0].1.contains("617"),
                "Qwen answer missing result"
            );
            Ok(())
        })??;
        eprintln!("ZED_IOS_AGENT_SEARCH_MODEL_OK Qwen · grep · approved · 617");
    }
    for (name, _) in inputs {
        std::fs::remove_file(folder.join(name))?;
    }
    std::fs::remove_dir(folder)?;
    Ok(())
}

thread_local! {
    static PEER_POINT:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
}

thread_local! {
    static GRIP_POINT:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
}
pub(super) fn locate_grip(p: gpui::Point<gpui::Pixels>) {
    GRIP_POINT.set(Some(p));
}

pub(super) fn locate_peer(d: gpui::Div) -> gpui::Div {
    d.on_children_prepainted(|bounds, _, _| PEER_POINT.set(bounds.last().map(|b| b.center())))
}

async fn pane_buttons(
    view: &gpui::WeakEntity<Workspace>,
    directory: &std::path::Path,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    use view::panes::layout;
    use workspace::pane;
    for (width, height, axis) in [
        (376., 526., None),
        (638., 294., Some(true)),
        (624., 802., Some(false)),
        (828., 504., Some(true)),
        (380., 215., None),
        (540., 380., None),
    ] {
        ensure!(
            layout(width, height, true) == axis,
            "Pane layout {width} {height}"
        );
    }
    let path = "price.rs";
    let next = "total.rs";
    let source = "pub fn price() -> u32 {\n    12\n}\n";
    let total = "use crate::price;\n\nfn total(n: u32) -> u32 {\n    price() * n\n}\n";
    std::fs::write(directory.join(path), source)?;
    std::fs::write(directory.join(next), total)?;
    let (editor, _) = open_completion_file(view, path, cx).await?;
    index_key(view, "cmd-\\", cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let split = w.split.as_ref().context("SplitRight shortcut")?;
        ensure!(split.second && split.mirror().is_some() && w.tabs.len() == 1);
        editor.update(cx, |e, cx| e.set_selected_text_range(0..3, window, cx));
        Ok(())
    })??;
    pane_transitions(view, cx).await?;
    index_key(view, "cmd-1", cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(!w.split.as_ref().context("First pane")?.second && w.tabs[0].editor == editor);
        let sel = editor
            .update(cx, |e, cx| e.selected_text_range(false, window, cx))
            .context("First cursor")?;
        ensure!(
            sel.range.start == source.len(),
            "First cursor {:?}",
            sel.range
        );
        editor.update(cx, |e, cx| {
            e.replace_text_in_range(None, "// TVA\n", window, cx)
        });
        Ok(())
    })??;
    index_key(view, "cmd-2", cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let split = w.split.as_ref().context("Second pane")?;
        let clone = split.mirror().context("Second editor")?;
        ensure!(
            w.tabs[0].dirty
                && clone != &editor
                && clone.read(cx).text(cx) == format!("{source}// TVA\n")
        );
        let sel = editor
            .update(cx, |e, cx| e.selected_text_range(false, window, cx))
            .context("Second cursor")?;
        ensure!(sel.range == (0..3), "Second cursor {:?}", sel.range);
        w.save(window, cx);
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    ensure!(std::fs::read_to_string(directory.join(path))? == format!("{source}// TVA\n"));
    dispatch_editor_action(view, pane::JoinAll, cx).await?;
    ensure!(view.read_with(cx, |w, _| w.split.is_none())?);
    PEER_POINT.set(None);
    dispatch_editor_action(view, pane::SplitDown::default(), cx).await?;
    view.update_in(cx, |w, window, cx| {
        window.dismiss_virtual_keyboard();
        w.choose(next.into(), false, window, cx);
    })?;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(
            w.tabs.len() == 2
                && w.active == 1
                && w.split.as_ref().context("Two files")?.other_index(w) == Some(0)
        );
        window.dismiss_virtual_keyboard();
        cx.notify();
        Ok(())
    })??;
    cx.background_executor()
        .timer(std::time::Duration::from_millis(450))
        .await;
    // Dismissing UIKit's keyboard can expose the pair one frame before
    // the shared strip disappears. Don't drag from the previous layout.
    GRIP_POINT.set(None);
    let mut previous = None;
    let mut stable = 0;
    for _ in 0..40 {
        let geometry = view.update_in(cx, |w, window, cx| {
            let visible = w.split.as_ref().and_then(|s| Some((s.axis()?, s.size)));
            if visible.is_none() {
                window.dismiss_virtual_keyboard();
            }
            cx.notify();
            visible.zip(GRIP_POINT.get())
        })?;
        if geometry.is_some() && geometry == previous {
            stable += 1;
            if stable == 3 {
                break;
            }
        } else {
            stable = 0
        }
        previous = geometry;
        cx.background_executor()
            .timer(std::time::Duration::from_millis(80))
            .await;
    }
    ensure!(stable == 3, "Unstable grip {previous:?}");
    let ((across, _), _) = previous.context("Missing pair")?;
    view.update_in(cx, |w, window, _| {
        eprintln!(
            "ZED_IOS_PANES_GEOMETRY {:?} {:?} {:?}",
            window.viewport_size(),
            window.insets().safe_area,
            w.split.as_ref().map(|s| (s.axis(), s.size))
        );
    })?;
    if std::env::var_os("ZED_IOS_PANES_CAPTURE").is_some() {
        eprintln!("ZED_IOS_PANES_VISIBLE");
        cx.background_executor()
            .timer(std::time::Duration::from_secs(3))
            .await;
    }
    ensure!(
        view.read_with(cx, |w, _| w.split.as_ref().and_then(|s| s.axis()).is_some())?,
        "Pane area"
    );
    let (tx, rx) = futures::channel::oneshot::channel();
    view.update_in(cx, |_, window, cx| {
        window.on_next_frame(move |window, cx| {
            use gpui::TouchPhase::*;
            let Some(origin) = GRIP_POINT.get() else {
                return;
            };
            for (phase, distance) in [(Started, 0.), (Moved, 14.), (Moved, 48.), (Ended, 48.)] {
                window.dispatch_event(
                    gpui::PlatformInput::Touch(gpui::TouchEvent {
                        id: gpui::TouchId(3),
                        phase,
                        position: origin
                            + if across {
                                gpui::point(px(distance), px(0.))
                            } else {
                                gpui::point(px(0.), px(distance))
                            },
                        predicted_position: None,
                        force: None,
                    }),
                    cx,
                );
            }
            let _ = tx.send(());
        });
        cx.notify();
    })?;
    rx.await?;
    ensure!(
        view.read_with(cx, |w, _| w.split.as_ref().is_some_and(|s| s.ratio > 0.54))?,
        "Touch resize"
    );
    dispatch_editor_action(view, workspace::ResetPaneSizes, cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.split.as_ref().is_some_and(|s| s.ratio == 0.5))?,
        "Reset size"
    );
    tap_control(view, &PEER_POINT, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(
            w.active == 0 && editor.focus_handle(cx).is_focused(window),
            "Pane touch active={} point={:?}",
            w.active,
            PEER_POINT.get()
        );
        Ok(())
    })??;
    index_key(view, "shift-escape", cx).await?;
    ensure!(view.read_with(cx, |w, _| {
        w.split
            .as_ref()
            .is_some_and(|s| s.zoom && s.axis().is_none())
    })?);
    dispatch_editor_action(view, workspace::ActivateNextPane, cx).await?;
    dispatch_editor_action(view, workspace::ToggleZoom, cx).await?;
    dispatch_editor_action(view, workspace::SwapPaneAdjacent, cx).await?;
    ensure!(view.read_with(cx, |w, _| w.active == 1
        && w.split.as_ref().is_some_and(|s| !s.zoom && !s.second))?);
    dispatch_editor_action(view, pane::JoinIntoNext, cx).await?;
    dispatch_editor_action(view, pane::SplitAndMoveLeft, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(
            w.split
                .as_ref()
                .is_some_and(|s| !s.second && s.other_index(w) == Some(0))
        );
        w.close(1, window, cx);
        ensure!(w.split.is_none() && w.tabs.len() == 1 && w.tabs[0].editor == editor);
        close_completion_file(w, window, cx)
    })??;
    for p in [path, next] {
        std::fs::remove_file(directory.join(p))?;
    }
    eprintln!(
        "ZED_IOS_PANES_OK shared buffer · two selections · save · touch · resize · reset · zoom · swap · join · move · close · size matrix"
    );
    Ok(())
}

type PaneSize = gpui::Size<gpui::Pixels>;
thread_local! {
    static PANE_FRAME:std::cell::Cell<Option<PaneSize>>=const{std::cell::Cell::new(None)};
    static PAIR:std::cell::Cell<Option<(PaneSize,PaneSize)>>=const{std::cell::Cell::new(None)};
}

pub(super) fn pane_viewport(d: gpui::Div) -> gpui::Div {
    d.when_some(PANE_FRAME.get(), |d, s| {
        d.flex_none().w(s.width).h(s.height)
    })
}

pub(super) fn measure_pair(d: gpui::Div) -> gpui::Div {
    d.on_children_prepainted(|bounds, _, _| {
        if let [first, _, last] = bounds.as_slice() {
            PAIR.set(Some((first.size, last.size)))
        }
    })
}

async fn pane_transitions(
    view: &gpui::WeakEntity<Workspace>,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    for (width, height, axis) in [
        (828., 504., Some(true)),
        (624., 802., Some(false)),
        (376., 526., None),
        (638., 294., Some(true)),
        (828., 504., Some(true)),
    ] {
        let size = gpui::size(px(width), px(height));
        PANE_FRAME.set(Some(size));
        PAIR.set(None);
        let (tx, rx) = futures::channel::oneshot::channel();
        view.update_in(cx, |_, window, cx| {
            window.on_next_frame(move |window, _| {
                window.on_next_frame(move |window, _| {
                    window.on_next_frame(move |_, _| {
                        let _ = tx.send(());
                    });
                    window.refresh();
                });
                window.refresh();
            });
            cx.notify();
        })?;
        rx.await?;
        view.update_in(cx, |w, _, _| -> Result<()> {
            let s = w.split.as_ref().context("Lost pane after resize")?;
            ensure!(
                s.size == size && s.axis() == axis && s.second && s.mirror().is_some(),
                "Viewport {:?} expected {:?}",
                s.size,
                size
            );
            if let Some(across) = axis {
                let (a, b) = PAIR.get().context("Both pane bounds")?;
                if across {
                    ensure!(
                        a.height == size.height
                            && b.height == size.height
                            && a.width + b.width + px(16.) == size.width,
                        "Columns {:?} {:?}",
                        a,
                        b
                    );
                } else {
                    ensure!(
                        a.width == size.width
                            && b.width == size.width
                            && a.height + b.height + px(16.) == size.height,
                        "Rows {:?} {:?}",
                        a,
                        b
                    );
                }
            }
            Ok(())
        })??;
    }
    PANE_FRAME.set(None);
    view.update_in(cx, |_, _, cx| cx.notify())?;
    eprintln!(
        "ZED_IOS_PANES_LAYOUT_OK GPUI · 828x504 columns · 624x802 rows · 376x526 single · 638x294 columns · 828x504 columns"
    );
    Ok(())
}

thread_local! {
    static TAB_PIN:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
}
pub(super) fn locate_pin(item: gpui::Div) -> gpui::Div {
    item.on_children_prepainted(|bounds, _, _| TAB_PIN.set(bounds.last().map(|b| b.center())))
}
async fn tab_buttons(
    view: &gpui::WeakEntity<Workspace>,
    directory: &std::path::Path,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    use workspace::pane;
    let paths = ["mod.rs", "tax.rs", "sum.rs"];
    for (p, source) in paths.into_iter().zip([
        "mod tax;\nmod sum;\n",
        "pub fn tax(price: u32) -> u32 {\n    price / 5\n}\n",
        "pub fn sum(price: u32) -> u32 {\n    price + tax(price)\n}\n",
    ]) {
        std::fs::write(directory.join(p), source)?;
        view.update_in(cx, |w, window, cx| w.choose(p.into(), false, window, cx))?;
        wait_for_storage(view, cx).await?;
    }
    let id = view.read_with(cx, |w, _| w.tabs[w.active].editor.entity_id())?;
    dispatch_editor_action(view, pane::AlternateFile, cx).await?;
    ensure!(view.read_with(cx, |w, _| w.tabs[w.active].path == "tax.rs")?);
    dispatch_editor_action(view, pane::AlternateFile, cx).await?;
    ensure!(view.read_with(cx, |w, _| w.tabs[w.active].editor.entity_id() == id)?);
    TAB_PIN.set(None);
    dispatch_editor_action(view, pane::TogglePinTab, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(w.active == 0 && w.tabs[0].pinned && w.tabs[0].editor.entity_id() == id);
        window.dismiss_virtual_keyboard();
        cx.notify();
        Ok(())
    })??;
    if std::env::var_os("ZED_IOS_TABS_CAPTURE").is_some() {
        cx.background_executor()
            .timer(std::time::Duration::from_millis(450))
            .await;
        eprintln!("ZED_IOS_TABS_VISIBLE");
        cx.background_executor()
            .timer(std::time::Duration::from_secs(3))
            .await;
    }
    tap_control(view, &TAB_PIN, cx).await?;
    ensure!(
        view.read_with(cx, |w, _| !w.tabs[0].pinned
            && w.tabs.len() == 3
            && w.active == 0)?,
        "Unpin touch"
    );
    dispatch_editor_action(view, pane::TogglePinTab, cx).await?;
    index_key(view, "cmd-w", cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.tabs.len() == 3
            && w.active == 1
            && w.tabs[0].pinned)?,
        "Protected pinned tab"
    );
    index_key(view, "ctrl-shift-pagedown", cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.active == 2 && w.tabs[2].path == paths[0])?,
        "Swap item"
    );
    dispatch_editor_action(view, pane::ActivateNextItem { wrap_around: false }, cx).await?;
    ensure!(view.read_with(cx, |w, _| w.active == 2)?);
    index_key(view, "alt-cmd-right", cx).await?;
    ensure!(view.read_with(cx, |w, _| w.active == 0)?, "Wrap");
    index_key(view, "alt-cmd-left", cx).await?;
    ensure!(view.read_with(cx, |w, _| w.active == 2)?, "Wrap back");
    index_key(view, "ctrl-2", cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(w.active == 1 && w.tabs[1].path == "tax.rs");
        w.tabs[1]
            .editor
            .update(cx, |e, cx| e.set_selected_text_range(7..10, window, cx));
        Ok(())
    })??;
    index_key(view, "cmd-w", cx).await?;
    ensure!(view.read_with(cx, |w, _| w.tabs.len() == 2)?);
    std::fs::write(directory.join("tax.rs"), "pub fn tax() -> u32 { 4 }\n")?;
    index_key(view, "cmd-shift-t", cx).await?;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(
            w.tabs.len() == 3 && w.active == 1 && w.tabs[1].path == "tax.rs",
            "Reopen at previous index"
        );
        let editor = &w.tabs[1].editor;
        ensure!(editor.read(cx).text(cx).contains("{ 4 }"));
        let selected = editor
            .update(cx, |e, cx| e.selected_text_range(false, window, cx))
            .context("Restored range")?;
        ensure!(selected.range == (7..10), "Selection after reopen");
        Ok(())
    })??;
    dispatch_editor_action(view, pane::UnpinAllTabs, cx).await?;
    index_key(view, "ctrl-0", cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(w.active == 2 && w.tabs.iter().all(|t| !t.pinned));
        for i in (0..3).rev() {
            w.close(i, window, cx);
        }
        ensure!(w.tabs.is_empty());
        w.reopen_tab(window, cx);
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(w.tabs.len() == 1 && w.tabs[0].path == "sum.rs");
        w.close(0, window, cx);
        w.closed.clear();
        Ok(())
    })??;
    close_group_buttons(view, directory, cx).await?;
    let folder = directory.join("reveal-nested");
    std::fs::create_dir(&folder)?;
    for i in 0..40 {
        std::fs::write(folder.join(format!("row-{i}.txt")), "fixture")?;
    }
    std::fs::write(folder.join("z-last.rs"), "fn last() {}")?;
    view.update_in(cx, |w, window, cx| {
        w.choose("reveal-nested/z-last.rs".into(), false, window, cx)
    })?;
    wait_for_storage(view, cx).await?;
    index_key(view, "cmd-shift-e", cx).await?;
    wait_for_storage(view, cx).await?;
    for _ in 0..100 {
        if view.read_with(cx, |w, _| w.file_scroll.offset().y < px(-400.))? {
            break;
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(12))
            .await;
    }
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(
            w.directory == "reveal-nested"
                && w.panel == Panel::Files
                && w.compact_panel
                && w.file_scroll.offset().y < px(-400.),
            "Reveal {} {:?}",
            w.directory,
            w.file_scroll.offset()
        );
        w.close(0, window, cx);
        w.closed.clear();
        w.choose(String::new(), true, window, cx);
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    std::fs::remove_dir_all(folder)?;
    for name in paths {
        std::fs::remove_file(directory.join(name))?;
    }
    eprintln!(
        "ZED_IOS_TABS_OK GPUI · pin · touch · protected close · swap · wrap · index · reopen · disk change · selection · last tab · alternate · reveal"
    );
    Ok(())
}

async fn close_group_buttons(
    view: &gpui::WeakEntity<Workspace>,
    directory: &std::path::Path,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    use workspace::pane;
    let a = directory.join("mod.rs");
    let b = directory.join("tax.rs");
    let original = std::fs::read_to_string(&a)?;
    let tax = std::fs::read_to_string(&b)?;
    let extra = directory.join("group.txt");
    std::fs::write(&extra, "text")?;
    for p in ["mod.rs", "tax.rs", "sum.rs", "group.txt"] {
        view.update_in(cx, |w, window, cx| w.choose(p.into(), false, window, cx))?;
        wait_for_storage(view, cx).await?;
    }
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(w.tabs.len() == 4);
        for t in &w.tabs[..2] {
            t.editor.update(cx, |e, cx| {
                e.replace_text_in_range(Some(0..0), "// changed\n", window, cx)
            });
        }
        w.toggle_pin(2, cx);
        Ok(())
    })??;
    dispatch_editor_action(view, pane::CloseCleanItems::default(), cx).await?;
    view.update_in(cx, |w, _, _| -> Result<()> {
        ensure!(
            w.tabs.len() == 3 && w.tabs[0].pinned && w.tabs[1].dirty && w.tabs[2].dirty,
            "Clean only"
        );
        Ok(())
    })??;
    dispatch_editor_action(view, pane::CloseAllItems::default(), cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(matches!(&w.form,Some(Form::Close(_,p,_)) if p=="mod.rs"));
        w.dismiss(window, cx);
        ensure!(w.tabs.len() == 3 && w.tabs[1].dirty && w.tabs[2].dirty);
        Ok(())
    })??;
    std::fs::write(&a, "outside\n")?;
    dispatch_editor_action(view, pane::CloseAllItems::default(), cx).await?;
    view.update_in(cx, |w, window, cx| w.save_and_close(window, cx))?;
    wait_for_storage(view, cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.error
            && w.form.is_none()
            && w.tabs.len() == 3
            && w.tabs[1].dirty
            && w.tabs[2].dirty)?,
        "Close conflict"
    );
    ensure!(std::fs::read_to_string(&a)? == "outside\n");
    std::fs::write(&a, &original)?;
    index_key(view, "ctrl-1", cx).await?;
    index_key(view, "alt-cmd-t", cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(matches!(&w.form,Some(Form::Close(_,p,_)) if p=="mod.rs"));
        w.save_and_close(window, cx);
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(
            w.tabs.len() == 2 && matches!(&w.form,Some(Form::Close(_,p,_)) if p=="tax.rs"),
            "Next dirty tab {}",
            w.notice
        );
        w.discard(window, cx);
        ensure!(w.tabs.len() == 1 && w.active == 0 && w.tabs[0].pinned);
        Ok(())
    })??;
    ensure!(
        std::fs::read_to_string(a)? == format!("// changed\n{original}")
            && std::fs::read_to_string(b)? == tax
    );
    for p in ["mod.rs", "tax.rs", "group.txt"] {
        view.update_in(cx, |w, window, cx| w.choose(p.into(), false, window, cx))?;
        wait_for_storage(view, cx).await?;
    }
    index_key(view, "ctrl-3", cx).await?;
    dispatch_editor_action(view, pane::CloseItemsToTheLeft::default(), cx).await?;
    dispatch_editor_action(view, pane::CloseItemsToTheRight::default(), cx).await?;
    ensure!(view.read_with(cx, |w, _| w.tabs.len() == 2
        && w.tabs[0].pinned
        && w.tabs[w.active].path == "tax.rs")?);
    dispatch_editor_action(
        view,
        pane::CloseAllItems {
            close_pinned: true,
            ..Default::default()
        },
        cx,
    )
    .await?;
    view.update_in(cx, |w, _, _| -> Result<()> {
        ensure!(w.tabs.is_empty());
        w.closed.clear();
        Ok(())
    })??;
    std::fs::remove_file(extra)?;
    eprintln!(
        "ZED_IOS_TABS_GROUP_OK clean · pinned · left · right · cancel · conflict · save · discard · all"
    );
    Ok(())
}

thread_local! {
    static RESUME_POINT:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
}
pub(super) fn locate_resume(frame: gpui::Div) -> gpui::Div {
    frame.on_children_prepainted(|b, _, _| RESUME_POINT.set(b.first().map(|b| b.center())))
}

pub(super) fn resume_stage(
    stage: String,
    id: uuid::Uuid,
    w: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Result<()> {
    ensure!(
        w.settings.readable
            && w.settings
                .recent
                .as_ref()
                .is_some_and(|(project, _)| *project == format!("QA-{id}"))
    );
    w.restore(window, cx);
    cx.spawn_in(window, async move |view, cx| {
        let result = run_resume_stage(&view, &stage, id, cx).await;
        let marker = match result {
            Ok(()) => "ok".to_owned(),
            Err(e) => format!("{e:#}"),
        };
        let _ = storage::atomic(
            &storage::data().join(format!("qa-{stage}-{id}.ok")),
            marker.as_bytes(),
        );
    })
    .detach();
    Ok(())
}

async fn run_resume_stage(
    view: &gpui::WeakEntity<Workspace>,
    stage: &str,
    id: uuid::Uuid,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    use std::time::Duration;
    wait_for_storage(view, cx).await?;
    if let Some(mode) = stage.strip_prefix("tree-img-") {
        return picture_smoke::run(view, mode, id, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-pd-") {
        return project_diagnostics_smoke::run(view, mode, id, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-env-") {
        return toolchain_smoke::run(view, mode, id, cx).await;
    }
    if let Some(stage) = stage.strip_prefix("tree-th-") {
        return thinking_smoke::run(view, stage, id, cx).await;
    }
    if let Some(stage) = stage.strip_prefix("tree-br-") {
        return branch_review_smoke::run(view, stage, id, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-ch-") {
        return calls_smoke::run(view, mode, id, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-ff-") {
        return finder_smoke::run(view, mode, id, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-tn-") {
        return tree_navigation_smoke::run(view, mode, id, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-dl-") {
        return download_smoke::run(view, mode, id, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-bm-") {
        return bookmarks_smoke::run(view, mode, id, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-ol-") {
        return outline_smoke::run(view, mode, id, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-eo-") {
        return entry_open_smoke::run(view, mode, id, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-sw-") {
        return tab_switcher_smoke::run(view, mode, id, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-nt-") {
        return new_thread_smoke::run(view, mode, id, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-mt-") {
        return thread_mention_smoke::run(view, mode, id, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-ad-") {
        return agent_diagnostics_smoke::run(view, mode, id, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-smx-") {
        return symbol_context_smoke::run(view, mode, id, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-dc-") {
        return directory_smoke::run(view, mode, id, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-ct-") {
        return context_smoke::run(view, mode, id, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-mq-") {
        return queue_smoke::run(view, mode, id, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-om-") {
        return thread_markdown_smoke::run(view, mode, id, cx).await;
    }
    if let Some(stage) = stage.strip_prefix("tree-ph-") {
        return saved_tool_smoke::run(view, stage, id, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-tc-") {
        return tool_card_smoke::run(view, mode, id, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-ts-") {
        return thread_search_smoke::run(view, mode, id, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-cp-") {
        return checkpoint_smoke::run(view, mode, id, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-rv-") {
        return review_smoke::run(view, mode, id, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-ap-") {
        return profile_smoke::run(view, mode, id, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-nb-") {
        return notebook_smoke::run(view, mode, id, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-repl-") {
        return repl_smoke::run(view, mode, id, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-debug-") {
        return debug_smoke::run(view, mode, id, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-task-") {
        return task_smoke::run(view, mode, id, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-tx-") {
        return exchange_smoke::run(view, mode, id, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-ds-") {
        return selector_smoke::run(view, mode, id, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-gt-").or_else(|| stage.strip_prefix("tree-gr-")).or_else(|| stage.strip_prefix("tree-gh-")).or_else(|| stage.strip_prefix("tree-gs-")) {
        return git_documents_smoke::project(view, mode, id, false, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-gl-") {
        return git_documents_smoke::project(view, mode, id, false, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-gp-") {
        return git_documents_smoke::project(view, mode, id, false, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-gi-") {
        return git_documents_smoke::project(view, mode, id, true, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-merge-") {
        return merge_smoke::run(view, mode, id, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-pred-") {
        return prediction_smoke::run(view, mode, id, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-ex-") {
        return ex_smoke::run(view, mode, id, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-modal-") {
        return modal_smoke::run(view, mode, id, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-format-") {
        return format_smoke::run(view, mode, id, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-hint-") {
        return hint_smoke::run(view, mode, id, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-fix-") {
        return fix_smoke::run(view, mode, id, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-signature-") {
        return signature_smoke::run(view, mode, id, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-data-") {
        return data_smoke::run(view, mode, id, cx).await;
    }
    if let Some(mode) = stage.strip_prefix("tree-md-") {
        return markdown_stage(view, mode, id, cx).await;
    }
    if stage.starts_with("tree-") {
        return tree_stage(view, stage, id, cx).await;
    }
    if stage.starts_with("ssh-recent-") {
        return recent_stage(view, stage, id, cx).await;
    }
    let remote = view.read_with(cx, |w, cx| -> Result<Remote> {
        ensure!(
            matches!(w.project, Some(Project::Local(_)))
                && w.tabs.len() == 1
                && w.tabs[0].editor.read(cx).text(cx) == "local\n",
            "Local restart: {}",
            w.notice
        );
        if stage.starts_with("ssh-manual-") {
            w.settings
                .servers
                .first()
                .cloned()
                .context("Manual profile")
        } else {
            Ok(storage::paired().context("Pair")?.server)
        }
    })??;
    if matches!(stage, "ssh-seed" | "ssh-manual-seed") {
        view.update_in(cx, |w, window, cx| {
            w.open_project(Project::Server(remote.clone()), window, cx)
        })?;
        wait_for_storage(view, cx).await?;
        for path in ["src/price.rs", "src/lost.rs", "src/total.rs"] {
            view.update_in(cx, |w, window, cx| -> Result<()> {
                ensure!(
                    matches!(w.project, Some(Project::Server(_))),
                    "Open SSH: {}",
                    w.notice
                );
                w.choose(path.into(), false, window, cx);
                Ok(())
            })??;
            wait_for_storage(view, cx).await?;
            view.read_with(cx, |w, _| ensure_tab(w, path))??;
        }
        view.update_in(cx, |w, window, cx| -> Result<()> {
            w.toggle_pin(0, cx);
            w.activate(0, window, cx);
            w.pane_command("pane::SplitDown", window, cx);
            w.activate(2, window, cx);
            ensure!(w.split.as_ref().and_then(|s| s.other_index(w)) == Some(0));
            w.tabs[2]
                .editor
                .update(cx, |e, cx| e.set_selected_text_range(3..8, window, cx));
            Ok(())
        })??;
        cx.background_executor()
            .timer(Duration::from_millis(450))
            .await;
        return view.read_with(cx, |w, _| {
            ensure!(
                w.settings.remote_session(&remote).is_some(),
                "No checkpoint: {}",
                w.notice
            );
            Ok(())
        })?;
    }
    if stage == "ssh-other" || stage == "ssh-corrupt" {
        ensure!(view.read_with(cx, |w, _| w.settings.remote_session(&remote).is_none())?);
        return Ok(());
    }
    ensure!(
        view.read_with(cx, |w, _| w.settings.remote_session(&remote).is_some())?,
        "Missing SSH layout"
    );
    if stage == "ssh-manual-forget" {
        view.update_in(cx, |w, window, cx| w.forget_profile(&remote, window, cx))?;
        wait_for_storage(view, cx).await?;
        ensure!(view.read_with(cx, |w, _| w.settings.servers.is_empty()
            && w.settings.remote_session(&remote).is_none())?);
        return Ok(());
    }
    if stage == "ssh-paired" {
        index_key(view, "ctrl-cmd-o", cx).await?;
        for _ in 0..250 {
            if RESUME_POINT.get().is_some() {
                break;
            }
            cx.background_executor()
                .timer(Duration::from_millis(10))
                .await;
        }
        ensure!(
            view.read_with(cx, |w, _| w.panel == Panel::Servers)? && RESUME_POINT.get().is_some(),
            "Resume not visible"
        );
        storage::atomic(
            &storage::data().join(format!("qa-screen-{id}.ok")),
            b"ready",
        )?;
        cx.background_executor()
            .timer(Duration::from_millis(1800))
            .await;
        tap_control(view, &RESUME_POINT, cx).await?;
    } else {
        view.update_in(cx, |w, window, cx| -> Result<()> {
            w.resume_remote(remote.clone(), window, cx);
            ensure!(w.busy, "Not launched: {}", w.notice);
            if stage == "ssh-race" {
                w.tabs[0].editor.update(cx, |e, cx| {
                    e.replace_text_in_range(None, "typed", window, cx)
                });
            }
            Ok(())
        })??;
    }
    wait_for_storage(view, cx).await?;
    if matches!(
        stage,
        "ssh-race" | "ssh-root" | "ssh-manual-key" | "ssh-empty"
    ) {
        return view.read_with(cx, |w, cx| {
            let text = w.tabs[0].editor.read(cx).text(cx);
            ensure!(
                matches!(w.project, Some(Project::Local(_))) && w.tabs.len() == 1 && w.error,
                "Lost local project: {}",
                w.notice
            );
            let safe = match stage {
                "ssh-race" => text.contains("typed") && w.tabs[0].dirty,
                "ssh-root" => w.notice.contains("dossier SSH a changé"),
                "ssh-empty" => w.notice.contains("Aucun fichier accessible"),
                _ => w.notice.contains("Clé du serveur modifiée"),
            };
            ensure!(
                safe && (stage == "ssh-race" || text == "local\n"),
                "{}: {}",
                stage,
                w.notice
            );
            Ok(())
        })?;
    }
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure_tab(w, "src/total.rs")?;
        ensure!(
            w.tabs.len() == 2
                && w.skipped == ["src/lost.rs"]
                && w.tabs[0].pinned
                && w.tabs[0].path == "src/price.rs",
            "Order: {}",
            w.notice
        );
        let s = w.split.as_ref().context("Missing split")?;
        ensure!(!s.columns && s.other_index(w) == Some(0));
        let e = &w.tabs[w.active].editor;
        ensure!(e.read(cx).text(cx) == "fn total() { changed(); }\n");
        ensure!(
            e.update(cx, |e, cx| e.selected_text_range(false, window, cx))
                .map(|s| s.range)
                == Some(3..8)
        );
        Ok(())
    })??;
    index_key(view, "ctrl-cmd-shift-o", cx).await?;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(
            w.panel == Panel::Files && w.directory == "src" && w.tabs.len() == 2,
            "Reopen: {}",
            w.notice
        );
        if stage == "ssh-close" {
            w.close(1, window, cx);
            w.toggle_pin(0, cx);
            w.close(0, window, cx);
            ensure!(w.tabs.is_empty() && w.settings.remote_session(&remote).is_none());
        }
        Ok(())
    })?
}
fn ensure_tab(w: &Workspace, path: &str) -> Result<()> {
    ensure!(
        matches!(w.project, Some(Project::Server(_)))
            && w.tabs.get(w.active).is_some_and(|t| t.path == path),
        "Open {path}: {}",
        w.notice
    );
    Ok(())
}

thread_local! {
    static RECENT_POINT:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
    static RECENT_REMOVE:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
}
pub(super) fn locate_recent(row: gpui::Div) -> gpui::Div {
    row.on_children_prepainted(|b, _, _| {
        RECENT_POINT.set(b.first().map(|b| b.center()));
        RECENT_REMOVE.set(b.get(1).map(|b| b.center()));
    })
}

async fn picker_keystroke(
    view: &gpui::WeakEntity<Workspace>,
    key: &'static str,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    ensure!(dispatch_key(view, key, cx).await?, "Unbound {key}");
    Ok(())
}
async fn dispatch_key(
    view: &gpui::WeakEntity<Workspace>,
    key: &'static str,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<bool> {
    let (tx, rx) = futures::channel::oneshot::channel();
    view.update_in(cx, |_, window, cx| {
        window.on_next_frame(move |window, cx| {
            let _ = tx.send(window.dispatch_keystroke(gpui::Keystroke::parse(key).unwrap(), cx));
        });
        cx.notify();
    })?;
    Ok(rx.await?)
}
async fn recent_stage(
    view: &gpui::WeakEntity<Workspace>,
    stage: &str,
    id: uuid::Uuid,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    use std::time::Duration;
    let home = format!("QA-{id}");
    let project = format!("clock-{}", &id.to_string()[..6]);
    let pause = Duration::from_millis(330);
    let at_home = |w: &Workspace, cx: &App| {
        matches!(&w.project,Some(Project::Local(local)) if local.name==home)
            && w.tabs.len() == 1
            && w.tabs[0].editor.read(cx).text(cx) == "local\n"
    };
    ensure!(view.read_with(cx, at_home)?, "Expected startup project");
    if stage == "ssh-recent-seed" {
        view.update_in(cx, |w, window, cx| w.open_local(&project, window, cx))?;
        wait_for_storage(view, cx).await?;
        for path in ["lib.rs", "src/total.rs"] {
            view.update_in(cx, |w, window, cx| w.choose(path.into(), false, window, cx))?;
            wait_for_storage(view, cx).await?;
        }
        view.update_in(cx, |w, window, cx| -> Result<()> {
            ensure!(w.tabs.len() == 2, "Seed: {}", w.notice);
            w.toggle_pin(0, cx);
            w.activate(0, window, cx);
            w.pane_command("pane::SplitRight", window, cx);
            w.activate(1, window, cx);
            w.tabs[1]
                .editor
                .update(cx, |e, cx| e.set_selected_text_range(3..8, window, cx));
            Ok(())
        })??;
        index_key(view, "alt-cmd-o", cx).await?;
        view.update_in(cx, |w, window, cx| -> Result<()> {
            ensure!(matches!(w.form, Some(Form::Recents)) && w.recent_rows(cx).len() == 2);
            w.input
                .update(cx, |e, cx| e.set_text("duo.txt", window, cx));
            ensure!(w.recent_rows(cx).len() == 1, "Path filter");
            w.submit_return(window, cx);
            Ok(())
        })??;
    } else if stage == "ssh-recent-round" {
        index_key(view, "alt-cmd-o", cx).await?;
        let (commands, filter) = view.update_in(cx, |w, window, cx| -> Result<_> {
            ensure!(matches!(w.form, Some(Form::Recents)));
            w.input.update(cx, |e, cx| e.set_text("clck", window, cx));
            Ok((
                EditorCommands::for_window(window).context("UIKit")?,
                w.input.entity_id(),
            ))
        })??;
        wait_responder(&commands, filter, false, cx).await?;
        cx.background_executor().timer(pause).await;
        view.read_with(cx, |w, cx| -> Result<()> {
            let rows = w.recent_rows(cx);
            ensure!(
                rows.len() == 2
                    && rows.iter().all(|r| r.title == project && r.available)
                    && rows[0].remote != rows[1].remote,
                "Homonyms: {:?}",
                rows.iter()
                    .map(|r| (&r.title, &r.detail))
                    .collect::<Vec<_>>()
            );
            Ok(())
        })??;
        picker_keystroke(view, "cmd-k", cx).await?;
        ensure!(
            view.read_with(cx, |w, _| w.recents.menu == Some(0))?,
            "Menu shortcut"
        );
        commands.send(Command::Next)?;
        ensure!(view.read_with(cx, |w, _| w.recents.menu == Some(1))?);
        commands.send(Command::Dismiss)?;
        commands.send(Command::Next)?;
        ensure!(view.read_with(cx, |w, _| w.recents.selected == 1)?);
        commands.send(Command::Previous)?;
        commands.send(Command::Dismiss)?;
        ensure!(view.read_with(cx, |w, cx| w.form.is_none()
            && !w.compact_panel
            && at_home(w, cx))?);
        index_key(view, "ctrl-r", cx).await?;
        cx.background_executor().timer(pause).await;
        ensure!(view.read_with(cx, |w, cx| {
            w.recent_rows(cx)
                .first()
                .is_some_and(|r| r.title == project && !r.remote)
        })?);
        view.update_in(cx, |_, window, _| window.dismiss_virtual_keyboard())?;
        storage::atomic(
            &storage::data().join(format!("qa-recents-{id}.ok")),
            b"ready",
        )?;
        cx.background_executor()
            .timer(Duration::from_millis(1700))
            .await;
        tap_control(view, &RECENT_POINT, cx).await?;
        wait_for_storage(view, cx).await?;
        view.update_in(cx, |w, window, cx| -> Result<()> {
            ensure!(
                matches!(&w.project,Some(Project::Local(l)) if l.name==project)
                    && w.tabs.len() == 2
                    && w.active == 1
                    && w.tabs[0].pinned,
                "Local: {}",
                w.notice
            );
            ensure!(
                w.split
                    .as_ref()
                    .is_some_and(|s| s.columns && s.other_index(w) == Some(0))
            );
            let e = &w.tabs[1].editor;
            ensure!(e.read(cx).text(cx) == "fn total() { local_changed(); }\n");
            ensure!(
                e.update(cx, |e, cx| e.selected_text_range(false, window, cx))
                    .map(|s| s.range)
                    == Some(3..8)
            );
            Ok(())
        })??;
        index_key(view, "ctrl-r", cx).await?;
        let filter = view.update_in(cx, |w, window, cx| {
            w.input
                .update(cx, |e, cx| e.set_text("127.0.0.1", window, cx));
            w.input.entity_id()
        })?;
        wait_responder(&commands, filter, false, cx).await?;
        ensure!(view.read_with(cx, |w, cx| w.recent_rows(cx).len() == 1
            && w.recent_rows(cx)[0].remote)?);
        commands.send(Command::Confirm)?;
        wait_for_storage(view, cx).await?;
        view.update_in(cx, |w, window, cx| -> Result<()> {
            ensure_tab(w, "src/total.rs")?;
            ensure!(
                w.tabs[w.active].editor.read(cx).text(cx) == "fn total() { changed(); }\n"
                    && w.split.as_ref().is_some_and(|s| !s.columns)
            );
            w.open_local(&home, window, cx);
            Ok(())
        })??;
    } else if stage == "ssh-recent-remove" {
        index_key(view, "alt-cmd-o", cx).await?;
        view.update_in(cx, |w, window, cx| {
            w.input
                .update(cx, |e, cx| e.set_text("src/total.rs", window, cx));
        })?;
        cx.background_executor().timer(pause).await;
        ensure!(view.read_with(cx, |w, cx| w.recent_rows(cx).len() == 1
            && !w.recent_rows(cx)[0].remote)?);
        tap_control(view, &RECENT_REMOVE, cx).await?;
        view.update_in(cx, |w, window, cx| -> Result<()> {
            ensure!(
                w.recent_rows(cx).is_empty()
                    && w.settings.servers.len() == 1
                    && w.settings.ssh_sessions.len() == 1
            );
            w.input
                .update(cx, |e, cx| e.set_text("history", window, cx));
            Ok(())
        })??;
        cx.background_executor().timer(pause).await;
        for (n, i) in [0, 11, 21].into_iter().enumerate() {
            view.update_in(cx, |w, _, cx| {
                w.recents.scroll.scroll_to_item(if i == 0 {
                    0
                } else if i == 11 {
                    12
                } else {
                    21
                });
                cx.notify();
            })?;
            cx.background_executor().timer(pause).await;
            let before = view.update_in(cx, |w, _, cx| -> Result<_> {
                let row = w.recent_rows(cx);
                let before = w.recents.scroll.offset().y;
                ensure!(
                    row.len() >= 22 && (i == 0 || before < px(-50.)),
                    "Scroll {i}: {before:?} n={}",
                    row.len()
                );
                w.recents.selected = i;
                Ok(before)
            })??;
            picker_keystroke(view, "shift-backspace", cx).await?;
            view.read_with(cx, |w, cx| -> Result<()> {
                let query = w.input.read(cx).text(cx);
                let count = w.recent_rows(cx).len();
                ensure!(
                    query == "history" && count == 23 - n && w.recents.selected < count,
                    "Remove {i}: query={query:?} count={count}"
                );
                Ok(())
            })??;
            cx.background_executor().timer(pause).await;
            let after = view.read_with(cx, |w, _| w.recents.scroll.offset().y)?;
            ensure!(
                after == before || (i == 21 && after > before && after <= before + px(57.)),
                "Scroll {i} {before:?} → {after:?}"
            );
        }
        picker_keystroke(view, "cmd-k", cx).await?;
        picker_keystroke(view, "down", cx).await?;
        picker_keystroke(view, "enter", cx).await?;
        ensure!(
            view.read_with(cx, |w, _| w.form.is_none() && w.panel == Panel::Servers)?,
            "Open SSH panel"
        );
    } else {
        index_key(view, "ctrl-r", cx).await?;
        cx.background_executor().timer(pause).await;
        view.update_in(cx, |w, window, cx| -> Result<()> {
            let offline = stage == "ssh-recent-offline";
            let row = w
                .recent_rows(cx)
                .into_iter()
                .find(|r| r.remote == offline && r.title == project)
                .context("Missing target")?;
            w.select_recent(&row.key, window, cx);
            ensure!(w.busy, "Not launched: {}", w.notice);
            if stage == "ssh-recent-race" {
                w.tabs[0].editor.update(cx, |e, cx| {
                    e.replace_text_in_range(None, "typed", window, cx)
                });
            }
            Ok(())
        })??;
        wait_for_storage(view, cx).await?;
        return view.read_with(cx, |w, cx| {
            ensure!(
                w.error && matches!(&w.project,Some(Project::Local(p)) if p.name==home),
                "Lost local project: {}",
                w.notice
            );
            if stage == "ssh-recent-race" {
                ensure!(w.tabs[0].dirty && w.tabs[0].editor.read(cx).text(cx).contains("typed"))
            } else {
                ensure!(at_home(w, cx))
            }
            if stage == "ssh-recent-replaced" {
                ensure!(w.notice.contains("dossier local a changé"), "{}", w.notice)
            }
            Ok(())
        })?;
    }
    wait_for_storage(view, cx).await?;
    cx.background_executor().timer(pause).await;
    ensure!(view.read_with(cx, at_home)?, "Return home");
    Ok(())
}

thread_local! {
    static TREE_POINT: std::cell::Cell<Option<gpui::Point<gpui::Pixels>>> = const {std::cell::Cell::new(None)};
    static DUPLICATE_POINT: std::cell::Cell<Option<gpui::Point<gpui::Pixels>>> = const {std::cell::Cell::new(None)};
    static RENAME_POINT: std::cell::Cell<Option<gpui::Point<gpui::Pixels>>> = const {std::cell::Cell::new(None)};
}
pub(super) fn locate_entry(row: gpui::Div) -> gpui::Div {
    row.on_children_prepainted(|b, _, _| TREE_POINT.set(b.get(1).map(|p| p.center())))
}
pub(super) fn locate_rename(row: gpui::Div) -> gpui::Div {
    row.on_children_prepainted(|b, _, _| {
        RENAME_POINT.set(b.first().map(|p| p.center()));
        DUPLICATE_POINT.set(b.get(1).map(|p| p.center()));
    })
}
async fn tree_stage(
    view: &gpui::WeakEntity<Workspace>,
    stage: &str,
    id: uuid::Uuid,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    use std::time::Duration;
    let local = stage == "tree-local";
    let ensure_tab = |w: &Workspace, path: &str| -> Result<()> {
        ensure!(
            matches!(w.project, Some(Project::Local(_))) == local
                && w.tabs.get(w.active).is_some_and(|t| t.path == path),
            "Open {path}: {}",
            w.notice
        );
        Ok(())
    };
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(
            w.tabs.len() == 1 && w.tabs[0].path == "duo.txt",
            "Startup {}",
            w.notice
        );
        if local {
            w.close(0, window, cx);
        } else {
            let remote = if stage == "tree-mac" {
                storage::paired().context("Pair")?.server
            } else {
                w.settings.servers.first().cloned().context("Manual")?
            };
            w.open_project(Project::Server(remote), window, cx);
        }
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    for path in [
        "src.v1/東京.test.rs",
        "src.v1/extras.txt",
        "src.v1/closed.py",
        "src.v1-other/ok.txt",
    ] {
        view.update_in(cx, |w, window, cx| w.choose(path.into(), false, window, cx))?;
        wait_for_storage(view, cx).await?;
        view.read_with(cx, |w, _| ensure_tab(w, path))??;
    }
    let editor = view.update_in(cx, |w, window, cx| {
        w.close(2, window, cx);
        w.toggle_pin(0, cx);
        w.activate(1, window, cx);
        w.pane_command("pane::SplitDown", window, cx);
        w.activate(0, window, cx);
        let editor = w.tabs[0].editor.clone();
        editor.update(cx, |e, cx| {
            e.set_selected_text_range(0..2, window, cx);
            e.replace_text_in_range(None, "43", window, cx);
        });
        w.choose(String::new(), true, window, cx);
        editor
    })?;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(
            w.entries.first().is_some_and(|e| e.name == "src.v1"),
            "Root {}",
            w.notice
        );
        TREE_POINT.set(None);
        RENAME_POINT.set(None);
        w.panel = Panel::Files;
        w.sidebar = true;
        w.compact_panel = !w.wide_layout(window);
        cx.notify();
        Ok(())
    })??;
    tap_control(view, &TREE_POINT, cx).await?;
    cx.background_executor()
        .timer(Duration::from_millis(300))
        .await;
    ensure!(
        view.read_with(cx, |w, _| w.tree_menu
            && w.tree_selection.as_deref() == Some("src.v1"))?,
        "Menu"
    );
    if local {
        storage::atomic(
            &storage::data().join(format!("qa-tree-screen-{id}.ok")),
            b"ready",
        )?;
        cx.background_executor()
            .timer(Duration::from_millis(1800))
            .await;
    }
    tap_control(view, &RENAME_POINT, cx).await?;
    wait_for_storage(view, cx).await?;
    let prompt = |w: &Workspace,
                  window: &mut Window,
                  cx: &mut Context<Workspace>,
                  end: usize|
     -> Result<()> {
        ensure!(
            matches!(w.form, Some(Form::RenameEntry(_))),
            "Form {}",
            w.notice
        );
        let selection = w
            .input
            .update(cx, |field, cx| field.selected_text_range(false, window, cx))
            .map(|s| s.range);
        ensure!(selection == Some(0..end), "Stem {selection:?}");
        Ok(())
    };
    view.update_in(cx, |w, window, cx| -> Result<()> {
        prompt(w, window, cx, 6)?;
        w.input.update(cx, |e, cx| e.set_text("cancel", window, cx));
        Ok(())
    })??;
    picker_keystroke(view, "escape", cx).await?;
    ensure!(
        view.read_with(cx, |w, cx| w.form.is_none()
            && !w.busy
            && w.tabs[0].path == "src.v1/東京.test.rs"
            && w.tabs[0].editor.read(cx).text(cx) == "43\n")?,
        "Cancel"
    );
    for key in ["cmd-n", "alt-cmd-n"] {
        picker_keystroke(view, key, cx).await?;
        ensure!(
            view.read_with(cx, |w, _| matches!(
                (&w.form, key),
                (Some(Form::File), "cmd-n") | (Some(Form::Folder), "alt-cmd-n")
            ))?,
            "New {key}"
        );
        picker_keystroke(view, "escape", cx).await?;
    }
    picker_keystroke(view, "shift-f10", cx).await?;
    ensure!(view.read_with(cx, |w, _| w.tree_menu)?, "Keyboard menu");
    picker_keystroke(view, "enter", cx).await?;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        prompt(w, window, cx, 6)?;
        for name in ["src.v1-other", "../escape", ".git", " src.next"] {
            w.input.update(cx, |e, cx| e.set_text(name, window, cx));
            ensure!(
                w.apply(window, cx).is_err() && w.form.is_some() && !w.busy,
                "Invalid {name}"
            );
        }
        w.input
            .update(cx, |e, cx| e.set_text("src.next", window, cx));
        w.apply(window, cx)
    })??;
    wait_for_storage(view, cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        ensure!(
            w.tabs[0].path == "src.next/東京.test.rs"
                && w.tabs[0].editor == editor
                && w.tabs[0].dirty
                && w.tabs[0].pinned
                && w.tabs[1].path == "src.next/extras.txt"
                && w.tabs[2].path == "src.v1-other/ok.txt"
                && w.split.as_ref().and_then(|s| s.other_index(w)) == Some(1),
            "Folder {}",
            w.notice
        );
        Ok(())
    })??;
    picker_keystroke(view, "space", cx).await?;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let i = w
            .entries
            .iter()
            .position(|e| e.name == "東京.test.rs")
            .context("File")?;
        w.select_entry(i, false, window, cx);
        Ok(())
    })??;
    // Cross a real SFTP timestamp boundary before changing the child.
    if !local {
        cx.background_executor()
            .timer(Duration::from_millis(1100))
            .await;
    }
    picker_keystroke(view, "f2", cx).await?;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        prompt(w, window, cx, 7)?;
        w.input
            .update(cx, |e, cx| e.set_text("name.py", window, cx));
        w.apply(window, cx)
    })??;
    wait_for_storage(view, cx).await?;
    for (key, path, dir) in [
        ("cmd-z", "src.next/東京.test.rs", "src.next"),
        ("cmd-z", "src.v1/東京.test.rs", "src.v1"),
        ("cmd-shift-z", "src.next/東京.test.rs", "src.next"),
        ("cmd-shift-z", "src.next/name.py", "src.next"),
    ] {
        picker_keystroke(view, key, cx).await?;
        wait_for_storage(view, cx).await?;
        view.read_with(cx, |w, _| -> Result<()> {
            ensure!(
                w.tabs[0].path == path && w.directory == dir && w.tabs[0].editor == editor,
                "{key}: {} {} {}",
                w.tabs[0].path,
                w.directory,
                w.notice
            );
            Ok(())
        })??;
    }
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(
            w.tabs[0].language_name().as_ref() == "Python",
            "Language {}",
            w.tabs[0].language_name()
        );
        w.edit("undo", window, cx);
        ensure!(editor.read(cx).text(cx) == "42\n", "Editor undo");
        w.edit("redo", window, cx);
        ensure!(editor.read(cx).text(cx) == "43\n", "Editor redo");
        Ok(())
    })??;
    cx.background_executor()
        .timer(Duration::from_millis(400))
        .await;
    let files = recovery::previous()?;
    ensure!(files.len() == 1, "Draft count {}", files.len());
    let record: serde_json::Value = serde_json::from_slice(&std::fs::read(&files[0])?)?;
    ensure!(
        record["path"] == "src.next/name.py"
            && record["text"] == "43\n"
            && record["remote"] == !local,
        "Draft path"
    );
    view.update_in(cx, |w, window, cx| w.save(window, cx))?;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(!w.tabs[0].dirty && w.tabs[0].pinned, "Save {}", w.notice);
        w.reopen_tab(window, cx);
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    cx.background_executor()
        .timer(Duration::from_millis(420))
        .await;
    ensure!(recovery::previous()?.is_empty(), "Checkpoint left");
    view.read_with(cx, |w, _| ensure_tab(w, "src.next/closed.py"))??;
    move_stage(view, id, local, cx).await?;
    copy_stage(view, id, local, cx).await?;
    trash_stage(view, id, stage, cx).await?;
    duplicate_stage(view, id, stage, cx).await?;
    directory_search_stage(view, id, stage, cx).await?;
    buffer_find_stage(view, id, stage, cx).await
}

thread_local! {
    static COPY_POINT: std::cell::Cell<Option<gpui::Point<gpui::Pixels>>> = const {std::cell::Cell::new(None)};
    static CUT_POINT: std::cell::Cell<Option<gpui::Point<gpui::Pixels>>> = const {std::cell::Cell::new(None)};
    static PASTE_POINT: std::cell::Cell<Option<gpui::Point<gpui::Pixels>>> = const {std::cell::Cell::new(None)};
}
pub(super) fn locate_cut(row: gpui::Div) -> gpui::Div {
    row.on_children_prepainted(|b, _, _| {
        CUT_POINT.set(b.first().map(|p| p.center()));
        COPY_POINT.set(b.get(1).map(|p| p.center()));
    })
}
pub(super) fn locate_paste(row: gpui::Div) -> gpui::Div {
    row.on_children_prepainted(|b, _, _| PASTE_POINT.set(b.first().map(|p| p.center())))
}
async fn move_stage(
    view: &gpui::WeakEntity<Workspace>,
    id: uuid::Uuid,
    local: bool,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    use std::time::Duration;
    const TARGET: &str = "src.v1-other/name copy 1.py";
    const BEFORE: &str = "src.next/name.py";
    let show = |w: &mut Workspace, dir: &str, window: &mut Window, cx: &mut Context<Workspace>| {
        w.choose(dir.to_string(), true, window, cx)
    };
    let select = |w: &mut Workspace,
                  name: &str,
                  menu: bool,
                  window: &mut Window,
                  cx: &mut Context<Workspace>|
     -> Result<()> {
        let i = w
            .entries
            .iter()
            .position(|e| e.name == name)
            .with_context(|| format!("Missing {name} in {}: {}", w.directory, w.notice))?;
        w.select_entry(i, menu, window, cx);
        Ok(())
    };
    let editor = view.update_in(cx, |w, window, cx| {
        w.activate(0, window, cx);
        let editor = w.tabs[0].editor.clone();
        editor.update(cx, |e, cx| {
            e.set_selected_text_range(0..2, window, cx);
            e.replace_text_in_range(None, "44", window, cx);
        });
        show(w, "src.next", window, cx);
        editor
    })?;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, window, cx| select(w, "name.py", false, window, cx))??;
    for key in ["cmd-x", "escape", "cmd-x"] {
        picker_keystroke(view, key, cx).await?;
        wait_for_storage(view, cx).await?;
        ensure!(
            view.read_with(cx, |w, _| w.entry_history.cut().is_some()
                == (key != "escape")
                && w.tabs[0].path == BEFORE)?,
            "Cut or cancel {key}"
        );
    }
    for (key, name) in [
        ("left", "src.next"),
        ("alt-down", "src.v1-other"),
        ("alt-up", "src.next"),
        ("alt-down", "src.v1-other"),
    ] {
        picker_keystroke(view, key, cx).await?;
        wait_for_storage(view, cx).await?;
        view.read_with(cx, |w, _| -> Result<()> {
            ensure!(
                w.directory.is_empty()
                    && w.tree_selection.as_deref() == Some(name)
                    && w.entry_history.cut().is_some(),
                "Browse {key} {:?} {}",
                w.tree_selection,
                w.notice
            );
            Ok(())
        })??;
    }
    for (key, expected) in [
        ("cmd-v", TARGET),
        ("cmd-z", BEFORE),
        ("cmd-shift-z", TARGET),
    ] {
        picker_keystroke(view, key, cx).await?;
        wait_for_storage(view, cx).await?;
        view.read_with(cx, |w, cx| -> Result<()> {
            ensure!(
                w.entry_history.cut().is_none()
                    && w.tabs[0].path == expected
                    && w.tabs[0].dirty
                    && w.tabs[0].pinned
                    && w.tabs[0].editor == editor
                    && editor.read(cx).text(cx) == "44\n",
                "Move {key}: {} {}",
                w.tabs[0].path,
                w.notice
            );
            Ok(())
        })??;
    }
    cx.background_executor()
        .timer(Duration::from_millis(330))
        .await;
    let drafts = recovery::previous()?;
    ensure!(drafts.len() == 1, "Moved draft");
    let draft: serde_json::Value = serde_json::from_slice(&std::fs::read(&drafts[0])?)?;
    ensure!(
        draft["path"] == TARGET && draft["text"] == "44\n",
        "Moved recovery path"
    );
    view.update_in(cx, |w, window, cx| w.save(window, cx))?;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(!w.tabs[0].dirty, "Moved save {}", w.notice);
        CUT_POINT.set(None);
        select(w, "src.next", true, window, cx)
    })??;
    tap_control(view, &CUT_POINT, cx).await?;
    wait_for_storage(view, cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w
            .entry_history
            .cut()
            .is_some_and(|s| s.path == "src.next"))?,
        "Touch cut"
    );
    picker_keystroke(view, "right", cx).await?;
    wait_for_storage(view, cx).await?;
    picker_keystroke(view, "cmd-v", cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        ensure!(
            !w.busy && w.entry_history.cut().is_some() && w.notice.contains("lui-même"),
            "Self-move {}",
            w.notice
        );
        Ok(())
    })??;
    for key in ["cmd-up", "alt-down", "right"] {
        picker_keystroke(view, key, cx).await?;
        wait_for_storage(view, cx).await?;
    }
    ensure!(
        view.read_with(cx, |w, _| w.directory == "src.v1-other")?,
        "Selected directory"
    );
    view.update_in(cx, |_, _, cx| {
        PASTE_POINT.set(None);
        cx.notify();
    })?;
    cx.background_executor()
        .timer(Duration::from_millis(350))
        .await;
    if local {
        storage::atomic(
            &storage::data().join(format!("qa-tree-paste-{id}.ok")),
            b"ready",
        )?;
        cx.background_executor()
            .timer(Duration::from_millis(1900))
            .await;
    }
    tap_control(view, &PASTE_POINT, cx).await?;
    wait_for_storage(view, cx).await?;
    for (key, folder) in [
        ("", "src.v1-other/src.next"),
        ("cmd-z", "src.next"),
        ("cmd-shift-z", "src.v1-other/src.next"),
    ] {
        if !key.is_empty() {
            picker_keystroke(view, key, cx).await?;
            wait_for_storage(view, cx).await?;
        }
        view.read_with(cx, |w, _| -> Result<()> {
            for file in ["extras.txt", "closed.py"] {
                ensure!(
                    w.tabs.iter().any(|t| t.path == join(folder, file)),
                    "Move folder {key} {file} {}",
                    w.notice
                );
            }
            ensure!(
                w.entries.iter().any(|e| e.name == "src.next") == folder.contains('/'),
                "Visible folder"
            );
            Ok(())
        })??;
    }
    view.update_in(cx, |w, window, cx| {
        select(w, "name copy 1.py", false, window, cx)
    })??;
    picker_keystroke(view, "f2", cx).await?;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(
            matches!(w.form, Some(Form::RenameEntry(_))),
            "Nested rename {}",
            w.notice
        );
        w.input
            .update(cx, |e, cx| e.set_text("archive/total.py", window, cx));
        w.apply(window, cx)
    })??;
    wait_for_storage(view, cx).await?;
    cx.background_executor()
        .timer(Duration::from_millis(450))
        .await;
    view.read_with(cx, |w, _| -> Result<()> {
        ensure!(
            w.tabs[0].path == "src.v1-other/archive/total.py"
                && w.tabs[0].editor == editor
                && !w.entries.iter().any(|e| e.name == "name copy 1.py"),
            "Nested move: {}",
            w.notice
        );
        Ok(())
    })?
}

async fn copy_stage(
    view: &gpui::WeakEntity<Workspace>,
    id: uuid::Uuid,
    local: bool,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    use std::time::Duration;
    let select = |w: &mut Workspace,
                  name: &str,
                  menu: bool,
                  window: &mut Window,
                  cx: &mut Context<Workspace>|
     -> Result<()> {
        let i = w
            .entries
            .iter()
            .position(|e| e.name == name)
            .with_context(|| format!("Missing {name} in {}: {}", w.directory, w.notice))?;
        w.select_entry(i, menu, window, cx);
        Ok(())
    };
    let check = |w: &mut Workspace,
                 expected: &str,
                 window: &mut Window,
                 cx: &mut Context<Workspace>|
     -> Result<()> {
        let name = w.input.read(cx).text(cx);
        ensure!(
            matches!(w.form, Some(Form::RenameEntry(_))) && name == expected,
            "Expected {expected}, got {name} {}",
            w.notice
        );
        let end = expected
            .strip_suffix(".py")
            .unwrap_or(expected)
            .encode_utf16()
            .count();
        let selection = w
            .input
            .update(cx, |field, cx| field.selected_text_range(false, window, cx))
            .map(|s| s.range);
        ensure!(selection == Some(0..end), "Copy stem {selection:?}");
        Ok(())
    };
    // A cut becomes a copy after a move, including after undo and redo.
    view.read_with(cx, |w, _| -> Result<()> {
        ensure!(
            w.entry_history
                .clipboard()
                .is_some_and(|s| s.path == "src.v1-other/src.next")
                && w.entry_history.cut().is_none(),
            "Lost clipboard after move"
        );
        Ok(())
    })??;
    picker_keystroke(view, "cmd-v", cx).await?;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, window, cx| check(w, "src.next copy", window, cx))??;
    picker_keystroke(view, "enter", cx).await?;
    view.update_in(cx, |w, window, cx| {
        COPY_POINT.set(None);
        select(w, "name.py", true, window, cx)
    })??;
    tap_control(view, &COPY_POINT, cx).await?;
    wait_for_storage(view, cx).await?;
    for (i, name) in ["name copy 1.py", "name copy 2.py"].iter().enumerate() {
        if i == 0 {
            view.update_in(cx, |_, _, cx| {
                PASTE_POINT.set(None);
                cx.notify();
            })?;
            tap_control(view, &PASTE_POINT, cx).await?;
        } else {
            picker_keystroke(view, "cmd-v", cx).await?;
        }
        wait_for_storage(view, cx).await?;
        view.update_in(cx, |w, window, cx| check(w, name, window, cx))??;
        if local && i == 1 {
            storage::atomic(
                &storage::data().join(format!("qa-tree-copy-{id}.ok")),
                b"ready",
            )?;
            cx.background_executor()
                .timer(Duration::from_millis(1950))
                .await;
        }
        picker_keystroke(view, if i == 0 { "enter" } else { "escape" }, cx).await?;
        view.update_in(cx, |w, _, cx| -> Result<()> {
            ensure!(
                w.tabs.len() == 5
                    && w.tabs[w.active].path == "src.v1-other/name copy 1.py"
                    && w.tabs[w.active].editor.read(cx).text(cx) == "taken\n",
                "Auto-open {i}"
            );
            if i == 0 {
                w.toggle_paste_open(cx);
            }
            Ok(())
        })??;
    }
    view.update_in(cx, |w, window, cx| select(w, "ok.txt", false, window, cx))??;
    picker_keystroke(view, "cmd-c", cx).await?;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, window, cx| select(w, "archive", false, window, cx))??;
    picker_keystroke(view, "cmd-v", cx).await?;
    wait_for_storage(view, cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        ensure!(
            w.form.is_none() && !w.error,
            "Copy into directory {}",
            w.notice
        );
        Ok(())
    })??;
    view.update_in(cx, |w, window, cx| {
        select(w, "unsupported", false, window, cx)
    })??;
    picker_keystroke(view, "cmd-c", cx).await?;
    wait_for_storage(view, cx).await?;
    picker_keystroke(view, "cmd-v", cx).await?;
    wait_for_storage(view, cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        ensure!(
            w.form.is_none() && w.error && !w.entries.iter().any(|e| e.name == "unsupported copy"),
            "Unsupported folder copied {}",
            w.notice
        );
        ensure!(
            w.tabs.len() == 5
                && w.tabs[0].pinned
                && w.tabs[0].path == "src.v1-other/archive/total.py",
            "Source tab changed"
        );
        Ok(())
    })??;
    picker_keystroke(view, "escape", cx).await?;
    if !local {
        view.update_in(cx, |w, window, cx| {
            select(w, "interrupted", false, window, cx)
        })??;
        picker_keystroke(view, "cmd-c", cx).await?;
        wait_for_storage(view, cx).await?;
        picker_keystroke(view, "cmd-v", cx).await?;
        wait_for_storage(view, cx).await?;
        ensure!(
            view.read_with(cx, |w, _| w.error
                && w.form.is_none()
                && !w.entries.iter().any(|e| e.name == "interrupted copy"))?,
            "Injected write failure"
        );
    }
    cx.background_executor()
        .timer(Duration::from_millis(400))
        .await;
    Ok(())
}

thread_local! {
    static TRASH_POINT: std::cell::Cell<Option<gpui::Point<gpui::Pixels>>> = const {std::cell::Cell::new(None)};
    static TRASH_CANCEL: std::cell::Cell<Option<gpui::Point<gpui::Pixels>>> = const {std::cell::Cell::new(None)};
}
pub(super) fn locate_trash(row: gpui::Div) -> gpui::Div {
    row.on_children_prepainted(|b, _, _| {
        TRASH_CANCEL.set(b.first().map(|p| p.center()));
        TRASH_POINT.set(b.get(1).map(|p| p.center()));
    })
}
async fn trash_stage(
    view: &gpui::WeakEntity<Workspace>,
    id: uuid::Uuid,
    stage: &str,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    use std::time::Duration;
    let select = |w: &mut Workspace,
                  name: &str,
                  window: &mut Window,
                  cx: &mut Context<Workspace>|
     -> Result<()> {
        w.panel = Panel::Files;
        w.sidebar = true;
        w.compact_panel = true;
        let i = w
            .entries
            .iter()
            .position(|e| e.name == name)
            .with_context(|| format!("Missing {name} {}", w.notice))?;
        w.select_entry(i, false, window, cx);
        Ok(())
    };
    let prompt = |w: &Workspace, name: &str| -> Result<()> {
        ensure!(
            matches!(&w.form,Some(Form::Trash(storage::TrashRequest::Put(i),_)) if i.path==format!("src.v1-other/{name}")),
            "Trash prompt {name} · {}",
            w.notice
        );
        Ok(())
    };
    view.update_in(cx, |w, window, cx| select(w, "src.next copy", window, cx))??;
    TRASH_POINT.set(None);
    TRASH_CANCEL.set(None);
    picker_keystroke(view, "cmd-backspace", cx).await?;
    wait_for_storage(view, cx).await?;
    if stage == "tree-sftp" {
        return view.read_with(cx, |w, _| {
            ensure!(
                w.error && w.notice.contains("SFTP simple") && w.form.is_none(),
                "SFTP {}",
                w.notice
            );
            Ok(())
        })?;
    }
    view.read_with(cx, |w, _| prompt(w, "src.next copy"))??;
    tap_control(view, &TRASH_CANCEL, cx).await?;
    for key in ["backspace", "delete"] {
        picker_keystroke(view, key, cx).await?;
        wait_for_storage(view, cx).await?;
        view.read_with(cx, |w, _| prompt(w, "src.next copy"))??;
        picker_keystroke(view, "escape", cx).await?;
    }
    view.read_with(cx, |w, _| -> Result<()> {
        ensure!(w.form.is_none(), "Cancel");
        Ok(())
    })??;
    picker_keystroke(view, "cmd-z", cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        prompt(w, "archive/ok.txt")?;
        w.apply(window, cx)
    })??;
    wait_for_storage(view, cx).await?;
    for action in ["gone", "retry"] {
        view.read_with(cx, |w, _| -> Result<()> {
            if action == "gone" {
                ensure!(!w.error, "Trash {}", w.notice)
            } else {
                ensure!(
                    w.error && w.notice.contains("existe déjà"),
                    "Expected conflict {}",
                    w.notice
                )
            }
            Ok(())
        })??;
        storage::atomic(
            &storage::data().join(format!("qa-tree-{action}-{id}.ok")),
            b"ready",
        )?;
        let ready = storage::data().join(format!("qa-tree-{action}-ready-{id}.ok"));
        for _ in 0..200 {
            if ready.exists() {
                break;
            }
            cx.background_executor()
                .timer(Duration::from_millis(25))
                .await;
        }
        ensure!(ready.exists(), "Conflict fixture {action}");
        picker_keystroke(view, "cmd-shift-z", cx).await?;
        wait_for_storage(view, cx).await?;
    }
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(!w.error, "Restore {}", w.notice);
        select(w, "src.next copy", window, cx)
    })??;
    TRASH_POINT.set(None);
    TRASH_CANCEL.set(None);
    picker_keystroke(view, "cmd-backspace", cx).await?;
    wait_for_storage(view, cx).await?;
    view.read_with(cx, |w, _| prompt(w, "src.next copy"))??;
    if stage == "tree-local" {
        storage::atomic(
            &storage::data().join(format!("qa-tree-trash-{id}.ok")),
            b"ready",
        )?;
        cx.background_executor()
            .timer(Duration::from_millis(1850))
            .await;
    }
    tap_control(view, &TRASH_POINT, cx).await?;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(
            !w.entries.iter().any(|e| e.name == "src.next copy"),
            "Folder trash · dialog {} · {}",
            w.form.is_some(),
            w.notice
        );
        w.entry_history = Default::default();
        w.list_trash(window, cx);
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let Some(Form::TrashList(items)) = &w.form else {
            anyhow::bail!("Trash list {}", w.notice)
        };
        ensure!(items.len() == 1 && items[0].folder, "Expected one folder");
        w.restore_item(items[0].clone(), None, window, cx);
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    for (name, form) in [("new-folder", Form::Folder), ("[été] test.md", Form::File)] {
        view.update_in(cx, |w, window, cx| -> Result<()> {
            ensure!(
                !w.error && w.entries.iter().any(|e| e.name == "src.next copy"),
                "Folder restore {}",
                w.notice
            );
            w.present(form, window, cx);
            w.input.update(cx, |e, cx| e.set_text(name, window, cx));
            w.apply(window, cx)
        })??;
        wait_for_storage(view, cx).await?;
        if name.ends_with("md") {
            view.update_in(cx, |w, window, cx| -> Result<()> {
                ensure!(w.tabs.len() == 6, "New {}", w.notice);
                w.tabs[w.active].editor.update(cx, |e, cx| {
                    e.replace_text_in_range(None, "brouillon", window, cx)
                });
                select(w, name, window, cx)
            })??;
            picker_keystroke(view, "cmd-z", cx).await?;
            view.update_in(cx, |w, window, cx| -> Result<()> {
                prompt(w, name)?;
                ensure!(
                    w.apply(window, cx).is_err() && !w.busy && w.tabs[w.active].dirty,
                    "Unprotected draft"
                );
                Ok(())
            })??;
            picker_keystroke(view, "escape", cx).await?;
            view.update_in(cx, |w, window, cx| -> Result<()> {
                ensure!(
                    w.form.is_none() && w.tabs[w.active].editor.read(cx).text(cx) == "brouillon",
                    "Draft after cancel"
                );
                w.save(window, cx);
                Ok(())
            })??;
            wait_for_storage(view, cx).await?;
        }
        view.update_in(cx, |w, window, cx| select(w, name, window, cx))??;
        picker_keystroke(view, "cmd-z", cx).await?;
        view.update_in(cx, |w, window, cx| -> Result<()> {
            prompt(w, name)?;
            w.apply(window, cx)
        })??;
        wait_for_storage(view, cx).await?;
        view.read_with(cx, |w, _| -> Result<()> {
            ensure!(
                !w.error && w.tabs.len() == 5 && !w.entries.iter().any(|e| e.name == name),
                "Undo {name} {}",
                w.notice
            );
            Ok(())
        })??;
        picker_keystroke(view, "cmd-shift-z", cx).await?;
        wait_for_storage(view, cx).await?;
        view.read_with(cx, |w, _| -> Result<()> {
            ensure!(
                !w.error && w.entries.iter().any(|e| e.name == name),
                "Redo {name} {}",
                w.notice
            );
            Ok(())
        })??;
    }
    Ok(())
}

async fn duplicate_stage(
    view: &gpui::WeakEntity<Workspace>,
    id: uuid::Uuid,
    stage: &str,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    use std::time::Duration;
    let local = stage == "tree-local";
    let select = |w: &mut Workspace,
                  name: &str,
                  menu: bool,
                  window: &mut Window,
                  cx: &mut Context<Workspace>|
     -> Result<()> {
        w.panel = Panel::Files;
        w.sidebar = true;
        w.compact_panel = true;
        let i = w
            .entries
            .iter()
            .position(|e| e.name == name)
            .with_context(|| format!("Missing {name} {}", w.notice))?;
        w.select_entry(i, menu, window, cx);
        Ok(())
    };
    let clip = |cx: &App| cx.read_from_clipboard().and_then(|item| item.text());
    let prefix = if local {
        format!("{}/QA-{id}", storage::projects().display())
    } else {
        String::new()
    };
    let selected = "src.v1-other/pending.txt";
    let editor_path = "src.v1-other/archive/selection.txt";
    view.update_in(cx, |w, window, cx| {
        w.choose(editor_path.into(), false, window, cx)
    })?;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(
            w.tabs.len() == 6 && w.tabs[w.active].path == editor_path,
            "Selection doc {}",
            w.notice
        );
        w.tabs[w.active]
            .editor
            .update(cx, |e, cx| e.set_selected_text_range(0..3, window, cx));
        Ok(())
    })??;
    picker_keystroke(view, "cmd-d", cx).await?;
    view.read_with(cx, |w, cx| -> Result<()> {
        ensure!(
            w.tabs[w.active].editor.read(cx).selections.count() == 2 && !w.busy,
            "Editor Cmd-D"
        );
        Ok(())
    })??;
    picker_keystroke(view, "cmd-k", cx).await?;
    picker_keystroke(view, "cmd-d", cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let editor = &w.tabs[w.active].editor;
        let selection = editor
            .update(cx, |e, cx| e.selected_text_range(false, window, cx))
            .map(|r| r.range);
        ensure!(
            editor.read(cx).selections.count() == 2 && selection == Some(12..15),
            "Skip selection {selection:?}"
        );
        Ok(())
    })??;
    picker_keystroke(view, "cmd-k", cx).await?;
    picker_keystroke(view, "p", cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(
            clip(cx) == Some(format!("{prefix}/{editor_path}")),
            "Editor path {}",
            w.notice
        );
        w.close(w.active, window, cx);
        w.choose("src.v1-other".into(), true, window, cx);
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, window, cx| {
        select(w, "pending.txt", false, window, cx)
    })??;
    picker_keystroke(view, "cmd-alt-c", cx).await?;
    ensure!(
        view.read_with(cx, |_, cx| clip(cx))? == Some(format!("{prefix}/{selected}")),
        "Absolute path"
    );
    picker_keystroke(view, "alt-cmd-shift-c", cx).await?;
    ensure!(
        view.read_with(cx, |_, cx| clip(cx))?.as_deref() == Some(selected),
        "Relative path"
    );
    picker_keystroke(view, "cmd-x", cx).await?;
    wait_for_storage(view, cx).await?;
    let preserved = |w: &Workspace, cx: &App| -> Result<()> {
        ensure!(
            w.entry_history.cut().is_some_and(|s| s.path == selected),
            "Lost cut {}",
            w.notice
        );
        ensure!(clip(cx).as_deref() == Some(selected), "Pasteboard replaced");
        Ok(())
    };
    view.update_in(cx, |w, window, cx| -> Result<()> {
        preserved(w, cx)?;
        select(
            w,
            if local { "unsupported" } else { "interrupted" },
            false,
            window,
            cx,
        )
    })??;
    picker_keystroke(view, "cmd-d", cx).await?;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(w.error && w.form.is_none(), "Unexpected duplicate success");
        preserved(w, cx)?;
        w.notice.clear();
        DUPLICATE_POINT.set(None);
        select(w, "src.next", true, window, cx)
    })??;
    if local {
        storage::atomic(
            &storage::data().join(format!("qa-tree-duplicate-{id}.ok")),
            b"ready",
        )?;
        cx.background_executor()
            .timer(Duration::from_millis(1850))
            .await;
    }
    tap_control(view, &DUPLICATE_POINT, cx).await?;
    wait_for_storage(view, cx).await?;
    let check = |w: &Workspace, name: &str, cx: &App| -> Result<()> {
        ensure!(
            matches!(w.form, Some(Form::RenameEntry(_)))
                && w.input.read(cx).text(cx) == name
                && w.entries.iter().any(|e| e.name == name),
            "Duplicate {name} · {}",
            w.notice
        );
        ensure!(w.tabs.len() == 5, "Unexpected auto-open");
        preserved(w, cx)
    };
    view.read_with(cx, |w, cx| check(w, "src.next copy 1", cx))??;
    picker_keystroke(view, "escape", cx).await?;
    for n in 3..=4 {
        view.update_in(cx, |w, window, cx| select(w, "name.py", false, window, cx))??;
        picker_keystroke(view, "cmd-d", cx).await?;
        wait_for_storage(view, cx).await?;
        view.read_with(cx, |w, cx| check(w, &format!("name copy {n}.py"), cx))??;
        picker_keystroke(view, "escape", cx).await?;
    }
    if stage != "tree-sftp" {
        picker_keystroke(view, "cmd-z", cx).await?;
        view.update_in(cx,|w,window,cx|->Result<()>{
            ensure!(matches!(&w.form,Some(Form::Trash(storage::TrashRequest::Put(i),_)) if i.path=="src.v1-other/name copy 4.py"),"Undo duplicate");
            w.apply(window,cx)
        })??;
        wait_for_storage(view, cx).await?;
        picker_keystroke(view, "cmd-shift-z", cx).await?;
        wait_for_storage(view, cx).await?;
    }
    view.update_in(cx, |w, window, cx| -> Result<()> {
        preserved(w, cx)?;
        select(w, "archive", false, window, cx)
    })??;
    picker_keystroke(view, "cmd-v", cx).await?;
    wait_for_storage(view, cx).await?;
    view.read_with(cx, |w, cx| -> Result<()> {
        ensure!(
            !w.error
                && w.entry_history.cut().is_none()
                && !w.entries.iter().any(|e| e.name == "pending.txt")
                && clip(cx).as_deref() == Some(selected),
            "Paste after duplication {}",
            w.notice
        );
        Ok(())
    })??;
    // The active editor is outside this directory. No row should be implicitly targeted.
    view.update_in(cx, |w, window, cx| {
        w.choose("src.v1-other/src.next/assets".into(), true, window, cx)
    })?;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, window, cx| {
        w.tree_selection = None;
        window.focus(&w.tree_focus, cx);
    })?;
    picker_keystroke(view, "cmd-d", cx).await?;
    wait_for_storage(view, cx).await?;
    view.read_with(cx, |w, _| -> Result<()> {
        ensure!(
            w.form.is_none() && !w.entries.iter().any(|e| e.name.contains(" copy")),
            "Unexpected fallback to first row"
        );
        Ok(())
    })??;
    Ok(())
}

thread_local! {
    static DIR_SEARCH_POINT: std::cell::Cell<Option<gpui::Point<gpui::Pixels>>> = const {std::cell::Cell::new(None)};
    static DIR_SCOPE_POINT: std::cell::Cell<Option<gpui::Point<gpui::Pixels>>> = const {std::cell::Cell::new(None)};
}
pub(super) fn locate_directory_search(row: gpui::Div) -> gpui::Div {
    row.on_children_prepainted(|b, _, _| DIR_SEARCH_POINT.set(b.first().map(|p| p.center())))
}
pub(super) fn locate_directory_scope(row: gpui::Div) -> gpui::Div {
    row.on_children_prepainted(|b, _, _| DIR_SCOPE_POINT.set(b.last().map(|p| p.center())))
}
async fn directory_search_stage(
    view: &gpui::WeakEntity<Workspace>,
    id: uuid::Uuid,
    stage: &str,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    use std::time::Duration;
    const ZONE: &str = "zone [a], !b";
    for (dir, name, scope, touch) in [
        ("", ZONE, ZONE, true),
        (ZONE, "source.txt", ZONE, false),
        ("", "outside.txt", "", false),
    ] {
        view.update_in(cx, |w, window, cx| w.choose(dir.into(), true, window, cx))?;
        wait_for_storage(view, cx).await?;
        view.update_in(cx, |w, window, cx| -> Result<()> {
            DIR_SEARCH_POINT.set(None);
            DIR_SCOPE_POINT.set(None);
            let i = w
                .entries
                .iter()
                .position(|e| e.name == name)
                .context("Directory selection")?;
            w.select_entry(i, touch, window, cx);
            Ok(())
        })??;
        if touch {
            tap_control(view, &DIR_SEARCH_POINT, cx).await?;
        } else {
            picker_keystroke(view, "cmd-alt-shift-f", cx).await?;
        }
        // A single-line filter must not dispatch the tree's duplicate action.
        let _ = dispatch_key(view, "cmd-d", cx).await?;
        view.update_in(cx, |w, window, cx| -> Result<()> {
            ensure!(
                !w.busy
                    && matches!(w.form, Some(Form::ProjectFind(_)))
                    && w.project_find.query.directory == scope,
                "Directory form {name} {}",
                w.notice
            );
            w.input
                .update(cx, |e, cx| e.set_text("duo-needle", window, cx));
            w.apply(window, cx)
        })??;
        wait_project_search(view, cx).await?;
        view.read_with(cx, |w, _| -> Result<()> {
            let report = w
                .project_find
                .result
                .as_ref()
                .with_context(|| w.project_find.error.clone())?;
            ensure!(
                report.hits.len() == if scope.is_empty() { 4 } else { 2 }
                    && report
                        .hits
                        .iter()
                        .all(|h| scope.is_empty() || h.path.starts_with("zone [a], !b/")),
                "Wrong directory result {name} {}",
                report.hits.len()
            );
            Ok(())
        })??;
        if touch {
            if stage == "tree-local" {
                storage::atomic(
                    &storage::data().join(format!("qa-tree-scope-{id}.ok")),
                    b"ready",
                )?;
                cx.background_executor()
                    .timer(Duration::from_millis(1850))
                    .await;
            }
            view.update_in(cx, |w, _, cx| {
                w.project_find.query.replacement = Some("update".to_string());
                w.run_project_find(cx);
            })?;
            wait_project_search(view, cx).await?;
            view.read_with(cx, |w, _| -> Result<()> {
                ensure!(
                    w.project_find.result.as_ref().is_some_and(
                        |r| r.hits.len() == 2 && r.hits.iter().all(|h| h.edit.is_some())
                    ),
                    "Preview outside directory"
                );
                DIR_SCOPE_POINT.set(None);
                Ok(())
            })??;
            view.update_in(cx, |_, _, cx| cx.notify())?;
            tap_control(view, &DIR_SCOPE_POINT, cx).await?;
            wait_project_search(view, cx).await?;
            view.read_with(cx, |w, _| -> Result<()> {
                ensure!(
                    w.project_find.query.directory.is_empty()
                        && w.project_find.query.replacement.is_none()
                        && w.project_find.result.as_ref().is_some_and(
                            |r| r.hits.len() == 4 && r.hits.iter().all(|h| h.edit.is_none())
                        ),
                    "Expanded replacement"
                );
                Ok(())
            })??;
        }
    }
    Ok(())
}

thread_local! {
    static FIND_MENU:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
    static FIND_REPLACE:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
}

pub(super) fn locate_find_options(row: gpui::Div, selected: bool) -> gpui::Div {
    row.on_children_prepainted(move |bounds, _, _| {
        FIND_REPLACE.set(bounds.get(if selected { 4 } else { 3 }).map(|p| p.center()));
    })
}

async fn buffer_find_stage(
    view: &gpui::WeakEntity<Workspace>,
    id: uuid::Uuid,
    stage: &str,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    const FILE: &str = "identifiants.txt";
    const TEXT: &str = "id1 id20 ID3 xid4\nid5 🦀 id1";
    const QUERY: &str = r"id(\d+)";
    view.update_in(cx, |w, window, cx| {
        w.panel = Panel::Files;
        w.sidebar = false;
        w.compact_panel = false;
        w.choose(FILE.into(), false, window, cx);
    })?;
    wait_for_storage(view, cx).await?;
    let editor = view.update_in(cx, |w, window, cx| -> Result<_> {
        let tab = &w.tabs[w.active];
        ensure!(
            tab.path == FILE && tab.editor.read(cx).text(cx) == TEXT,
            "Open fixture {}",
            w.notice
        );
        tab.editor
            .update(cx, |e, cx| e.set_selected_text_range(0..17, window, cx));
        window.focus(&tab.editor.focus_handle(cx), cx);
        FIND_MENU.set(None);
        FIND_REPLACE.set(None);
        Ok(tab.editor.clone())
    })??;
    picker_keystroke(view, "cmd-alt-l", cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(
            matches!(w.form, Some(Form::Find)) && w.tabs[w.active].find.scoped,
            "Open in selection {}",
            w.notice
        );
        w.input.update(cx, |e, cx| e.set_text(QUERY, window, cx));
        Ok(())
    })??;
    for (key, n) in [("cmd-alt-x", "4"), ("cmd-alt-w", "3"), ("cmd-alt-c", "2")] {
        picker_keystroke(view, key, cx).await?;
        view.read_with(cx, |w, _| -> Result<()> {
            let count = w.search.as_ref().context("Search index")?.position();
            ensure!(
                count.ends_with(&format!("/{n}")),
                "{key} found {count} {}",
                w.notice
            );
            Ok(())
        })??;
    }
    for (key, expected) in [("cmd-g", "1/2"), ("cmd-shift-g", "2/2")] {
        picker_keystroke(view, key, cx).await?;
        view.read_with(cx, |w, _| -> Result<()> {
            let count = w.search.as_ref().context("Navigation")?.position();
            ensure!(count == expected, "{key} reached {count}");
            Ok(())
        })??;
    }
    view.update_in(cx, |w, window, cx| {
        w.input.update(cx, |e, cx| e.set_text("(", window, cx))
    })?;
    ensure!(
        view.read_with(cx, |w, _| w
            .search
            .as_ref()
            .is_some_and(|s| s.position() == "⚠"))?,
        "Malformed expression"
    );
    for (key, expected) in [("up", QUERY), ("down", "("), ("up", QUERY)] {
        picker_keystroke(view, key, cx).await?;
        ensure!(
            view.read_with(cx, |w, cx| w.input.read(cx).text(cx) == expected)?,
            "History {key}"
        );
    }
    for (key, n) in [("cmd-alt-l", "4"), ("cmd-alt-l", "2")] {
        picker_keystroke(view, key, cx).await?;
        let (count, scoped) = view.read_with(cx, |w, _| {
            (
                w.search.as_ref().map(|s| s.position()).unwrap_or_default(),
                w.tabs[w.active].find.scoped,
            )
        })?;
        ensure!(
            count.ends_with(&format!("/{n}")) && scoped == (n == "2"),
            "Toggle scope {n} actual {count} scoped={scoped}"
        );
    }
    tap_control(view, &FIND_MENU, cx).await?;
    tap_control(view, &FIND_REPLACE, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let f = &w.tabs[w.active].find;
        let field = f.replacement.as_ref().context("Replace menu")?;
        ensure!(
            f.replace && field.focus_handle(cx).is_focused(window),
            "Replacement focus"
        );
        field.update(cx, |e, cx| e.set_text("réf-$1", window, cx));
        Ok(())
    })??;
    if stage == "tree-local" {
        storage::atomic(
            &storage::data().join(format!("qa-tree-find-{id}.ok")),
            b"ready",
        )?;
        cx.background_executor()
            .timer(std::time::Duration::from_millis(1700))
            .await;
    }
    picker_keystroke(view, "enter", cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let text = editor.read(cx).text(cx);
        ensure!(
            text == "id1 réf-20 ID3 xid4\nid5 🦀 id1" || text == "réf-1 id20 ID3 xid4\nid5 🦀 id1",
            "Replace next {text:?} {}",
            w.notice
        );
        ensure!(
            w.search.as_ref().is_some_and(|s| s.position() == "1/1"),
            "Advance after replacement"
        );
        editor.update(cx, |e, cx| e.undo(&Undo, window, cx));
        Ok(())
    })??;
    picker_keystroke(view, "cmd-enter", cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let text = editor.read(cx).text(cx);
        ensure!(
            text == "réf-1 réf-20 ID3 xid4\nid5 🦀 id1",
            "Replace all {text:?} {}",
            w.notice
        );
        editor.update(cx, |e, cx| e.undo(&Undo, window, cx));
        ensure!(editor.read(cx).text(cx) == TEXT, "Undo all");
        Ok(())
    })??;
    picker_keystroke(view, "alt-enter", cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(
            w.form.is_none() && editor.read(cx).selections.count() == 2 && !w.tabs[w.active].dirty,
            "Select all {}",
            w.notice
        );
        editor.update(cx, |e, cx| e.set_selected_text_range(1..1, window, cx));
        Ok(())
    })??;
    picker_keystroke(view, "cmd-alt-l", cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w.form.is_none()
            && w.notice.contains("Sélectionnez"))?,
        "Empty selection"
    );
    picker_keystroke(view, "cmd-e", cx).await?;
    for (key, expected) in [("cmd-g", 25..28), ("cmd-shift-g", 0..3)] {
        picker_keystroke(view, key, cx).await?;
        view.update_in(cx, |w, window, cx| -> Result<()> {
            let selected = editor
                .update(cx, |e, cx| e.selected_text_range(false, window, cx))
                .map(|s| s.range);
            ensure!(
                w.form.is_none() && selected == Some(expected),
                "Word {key} {selected:?} {}",
                w.tabs[w.active].query
            );
            Ok(())
        })??;
    }
    for expected in [true, false, true] {
        picker_keystroke(view, "cmd-alt-f", cx).await?;
        ensure!(
            view.read_with(cx, |w, _| w.tabs[w.active].find.replace == expected)?,
            "Toggle replace {expected}"
        );
    }
    picker_keystroke(view, "cmd-alt-w", cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let f = &w.tabs[w.active].find;
        ensure!(
            f.replace && !f.scoped && !f.word && f.regex,
            "Deploy replace"
        );
        w.input
            .update(cx, |e, cx| e.set_text(r"(?<=id)(\d+)", window, cx));
        f.replacement
            .as_ref()
            .unwrap()
            .update(cx, |e, cx| e.set_text("$1ème", window, cx));
        Ok(())
    })??;
    picker_keystroke(view, "cmd-enter", cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let text = editor.read(cx).text(cx);
        ensure!(
            text == "id1ème id20ème ID3 xid4ème\nid5ème 🦀 id1ème",
            "Lookbehind {text:?} {}",
            w.notice
        );
        editor.update(cx, |e, cx| e.undo(&Undo, window, cx));
        w.dismiss(window, cx);
        Ok(())
    })??;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        w.close(w.active, window, cx);
        ensure!(w.form.is_none() && w.tabs.len() == 5, "Close sample");
        Ok(())
    })??;
    Ok(())
}

async fn markdown_ready(
    view: &gpui::WeakEntity<Workspace>,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    for _ in 0..300 {
        cx.background_executor()
            .timer(std::time::Duration::from_millis(16))
            .await;
        if view.read_with(cx, |w, cx| {
            let Some(v) = &w.preview.view else {
                return false;
            };
            let m = v.markdown.read(cx);
            let e = &w.tabs[w.active].editor;
            v.id == e.entity_id()
                && !m.is_parsing()
                && m.parsed_markdown_snapshot().source.as_ref() == e.read(cx).text(cx)
                // The preview reports the available split size one frame after layout.
                && v.viewport.width > px(0.)
                && v.viewport.height > px(0.)
                && v.scroll.bounds().size.height > px(0.)
        })? {
            return Ok(());
        }
    }
    anyhow::bail!(
        "Preview timeout {:?}",
        view.read_with(cx, |w, cx| w.preview.view.as_ref().map(|v| (
            v.mode,
            v.scroll.bounds(),
            v.markdown.read(cx).is_parsing(),
            w.notice.clone()
        )))?
    )
}

// Points in the fixed portrait QA fixture, relative to the preview's content viewport.
async fn tap_markdown(
    view: &gpui::WeakEntity<Workspace>,
    x: f32,
    y: f32,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    let (tx, rx) = futures::channel::oneshot::channel();
    view.update_in(cx, |w, window, cx| {
        let bounds = w.preview.view.as_ref().unwrap().scroll.bounds();
        let scale = bounds.size.width / 470.;
        let target = bounds.origin + gpui::point(scale * x, scale * y);
        window.on_next_frame(move |window, cx| {
            tap(target, window, cx);
            let _ = tx.send(());
        });
        cx.notify();
    })?;
    rx.await?;
    cx.background_executor()
        .timer(std::time::Duration::from_millis(180))
        .await;
    Ok(())
}

async fn markdown_stage(
    view: &gpui::WeakEntity<Workspace>,
    mode: &str,
    id: uuid::Uuid,
    cx: &mut gpui::AsyncWindowContext,
) -> Result<()> {
    use std::time::Duration;
    use view::preview::Mode;
    for (width, height, expected) in [
        (340., 510., Some(false)),
        (660., 212., Some(true)),
        (570., 767., Some(false)),
        (855., 490., Some(true)),
        (340., 230., None),
        (680., 140., None),
    ] {
        ensure!(
            view::preview::split_axis(gpui::size(px(width), px(height))) == expected,
            "Layout {width} {height}"
        );
    }
    let delay =
        |cx: &gpui::AsyncWindowContext| cx.background_executor().timer(Duration::from_millis(100));
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(
            w.tabs.len() == 1 && w.tabs[0].path == "duo.txt",
            "Initial {}",
            w.notice
        );
        if mode != "local" {
            let remote = if mode == "mac" {
                storage::paired().context("Pair")?.server
            } else {
                w.settings.servers.first().cloned().context("Manual")?
            };
            w.open_project(Project::Server(remote), window, cx);
        }
        Ok(())
    })??;
    wait_for_storage(view, cx).await?;
    view.update_in(cx, |w, window, cx| {
        w.sidebar = false;
        w.compact_panel = false;
        w.choose("docs/guide.md".into(), false, window, cx)
    })?;
    wait_for_storage(view, cx).await?;
    let editor = view.update_in(cx, |w, window, cx| -> Result<_> {
        let tab = w.tabs.get(w.active).context("Guide")?;
        ensure!(
            tab.path == "docs/guide.md" && tab.language_name().as_ref() == "Markdown",
            "Source {} {}",
            tab.path,
            w.notice
        );
        window.focus(&tab.editor.focus_handle(cx), cx);
        Ok(tab.editor.clone())
    })??;
    picker_keystroke(view, "cmd-shift-v", cx).await?;
    markdown_ready(view, cx).await?;
    let (token, source) = view.read_with(cx, |w, cx| -> Result<_> {
        let v = w.preview.view.as_ref().context("Missing")?;
        let parsed = v.markdown.read(cx).parsed_markdown_snapshot();
        ensure!(
            v.mode == Mode::Single
                && parsed.heading_slugs.contains_key("fin")
                && parsed.root_block_starts.len() > 24,
            "Parse {} {:?}",
            parsed.root_block_starts.len(),
            parsed.heading_slugs
        );
        ensure!(
            parsed.languages_by_name.iter().next().is_some(),
            "Syntax highlighting"
        );
        Ok((v.markdown.entity_id(), parsed.source.clone()))
    })??;
    if mode == "local" {
        storage::atomic(
            &storage::data().join(format!("qa-md-single-{id}.ok")),
            b"ready",
        )?;
        cx.background_executor()
            .timer(Duration::from_millis(1450))
            .await;
    }
    for (key, down) in [
        ("down", true),
        ("up", false),
        ("pagedown", true),
        ("pageup", false),
        ("alt-down", true),
        ("alt-up", false),
        ("cmd-down", true),
        ("cmd-up", false),
    ] {
        let before = view.read_with(cx, |w, _| {
            w.preview.view.as_ref().unwrap().scroll.offset().y
        })?;
        picker_keystroke(view, key, cx).await?;
        delay(cx).await;
        let (after, max) = view.read_with(cx, |w, _| {
            let v = w.preview.view.as_ref().unwrap();
            (v.scroll.offset().y, v.scroll.max_offset().y)
        })?;
        ensure!(
            if down { after < before } else { after > before },
            "Scroll {key} {before:?} -> {after:?}, max={max:?}"
        );
    }
    view.update_in(cx, |w, window, cx| -> Result<()> {
        for href in [
            "https://example.invalid",
            "../../private",
            "file:///tmp/x",
            "%2e%2e/%2e%2e/out",
            ".git/config",
            "#unknown",
        ] {
            ensure!(
                w.markdown_link(token, &source, href, window, cx).is_err(),
                "Should reject {href}"
            );
        }
        Ok(())
    })??;
    tap_markdown(view, 125., 38., cx).await?;
    ensure!(
        view.update_in(cx, |_, window, cx| editor.update(cx, |e, cx| e
            .selected_text_range(false, window, cx)
            .is_some_and(|s| (2..16).contains(&s.range.start))))?,
        "Touch to source"
    );
    tap_markdown(view, 129., 585., cx).await?;
    ensure!(
        view.read_with(cx, |w, _| w
            .preview
            .view
            .as_ref()
            .unwrap()
            .scroll
            .offset()
            .y
            < px(-100.))?,
        "Heading"
    );
    picker_keystroke(view, "cmd-up", cx).await?;
    delay(cx).await;
    let first = source.find("[ ]").context("Marker")?;
    tap_markdown(view, 59., 98., cx).await?;
    markdown_ready(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(
            editor.read(cx).text(cx).contains("[x] Relire") && w.tabs[w.active].dirty,
            "Task edit"
        );
        ensure!(
            w.toggle_markdown_task(token, &source, first..first + 3, true, window, cx)
                .is_err(),
            "Stale task"
        );
        editor.update(cx, |e, cx| e.undo(&Undo, window, cx));
        Ok(())
    })??;
    markdown_ready(view, cx).await?;
    picker_keystroke(view, "cmd-shift-v", cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(
            w.preview.view.is_none()
                && editor.focus_handle(cx).is_focused(window)
                && editor.read(cx).text(cx) == source.as_ref(),
            "Back to editor"
        );
        Ok(())
    })??;
    picker_keystroke(view, "cmd-k", cx).await?;
    picker_keystroke(view, "v", cx).await?;
    markdown_ready(view, cx).await?;
    // UIKit can still be animating the keyboard out on a freshly created Duo.
    // Wait for the real split layout, not merely the first non-empty panel.
    for _ in 0..120 {
        if view.read_with(cx, |w, _| {
            w.preview.view.as_ref().is_some_and(|v| {
                v.mode == Mode::Side && view::preview::split_axis(v.viewport).is_some()
            })
        })? {
            break;
        }
        cx.background_executor()
            .timer(Duration::from_millis(16))
            .await;
    }
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let v = w.preview.view.as_ref().context("Side")?;
        ensure!(
            v.mode == Mode::Side && view::preview::split_axis(v.viewport).is_some(),
            "Split {:?}",
            v.viewport
        );
        window.focus(&editor.focus_handle(cx), cx);
        editor.update(cx, |e, cx| {
            e.set_selected_text_range(2..16, window, cx);
            e.replace_text_in_range(None, "Journal de bord", window, cx);
        });
        Ok(())
    })??;
    markdown_ready(view, cx).await?;
    ensure!(
        view.read_with(cx, |w, cx| w
            .preview
            .view
            .as_ref()
            .unwrap()
            .markdown
            .read(cx)
            .parsed_markdown_snapshot()
            .source
            .starts_with("# Journal de bord"))?,
        "Live"
    );
    if mode == "local" {
        storage::atomic(
            &storage::data().join(format!("qa-md-side-{id}.ok")),
            b"ready",
        )?;
        cx.background_executor()
            .timer(Duration::from_millis(1450))
            .await;
    }
    view.update_in(cx, |w, window, cx| {
        editor.update(cx, |e, cx| e.undo(&Undo, window, cx));
        window.dispatch_action(Box::new(markdown_preview::OpenFollowingPreview), cx);
        w.focus(window, cx);
    })?;
    markdown_ready(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        let v = w.preview.view.as_ref().context("Follow")?;
        ensure!(
            v.mode == Mode::Follow && editor.read(cx).text(cx) == source.as_ref(),
            "Restored"
        );
        w.markdown_link(
            v.markdown.entity_id(),
            &source,
            "notes%20duo.md#annexe",
            window,
            cx,
        )
    })??;
    wait_for_storage(view, cx).await?;
    markdown_ready(view, cx).await?;
    view.update_in(cx, |w, window, cx| -> Result<()> {
        ensure!(
            w.tabs[w.active].path == "docs/notes duo.md"
                && w.preview
                    .view
                    .as_ref()
                    .is_some_and(|v| v.mode == Mode::Follow
                        && v.markdown.read(cx).source().contains("Été 🦀")),
            "Linked document {}",
            w.notice
        );
        let index = w
            .tabs
            .iter()
            .position(|t| t.editor == editor)
            .context("Original tab")?;
        w.activate(index, window, cx);
        Ok(())
    })??;
    markdown_ready(view, cx).await?;
    view.read_with(cx, |w, cx| -> Result<()> {
        let v = w.preview.view.as_ref().context("Following")?;
        ensure!(
            v.mode == Mode::Follow
                && v.id == editor.entity_id()
                && v.markdown.read(cx).source() == &source
                && !w.tabs[w.active].dirty,
            "Follow update"
        );
        Ok(())
    })??;
    Ok(())
}

thread_local! {
    static IMAGE_BAR:std::cell::RefCell<Vec<gpui::Point<gpui::Pixels>>>=const{std::cell::RefCell::new(Vec::new())};
}
pub(super) fn locate_picture_bar(row: gpui::Div) -> gpui::Div {
    row.on_children_prepainted(|b, _, _| {
        IMAGE_BAR.with(|v| *v.borrow_mut() = b.iter().map(|b| b.center()).collect())
    })
}

#[path = "picture_smoke.rs"]
mod picture_smoke;

thread_local! {
    static IMAGE_VIEWPORT:std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
}
pub(super) fn locate_picture(row: gpui::Div) -> gpui::Div {
    row.on_children_prepainted(|b, _, _| IMAGE_VIEWPORT.set(b.first().copied()))
}

#[path = "data_smoke.rs"]
mod data_smoke;

#[path = "signature_smoke.rs"]
mod signature_smoke;

#[path = "fix_smoke.rs"]
mod fix_smoke;

#[path = "semantic_smoke.rs"]
mod semantic_smoke;

#[path = "checkpoint_smoke.rs"]
pub(super) mod checkpoint_smoke;
#[path = "debug_smoke.rs"]
mod debug_smoke;
#[path = "ex_smoke.rs"]
mod ex_smoke;
#[path = "format_smoke.rs"]
mod format_smoke;
#[path = "hint_smoke.rs"]
mod hint_smoke;
#[path = "merge_smoke.rs"]
pub(super) mod merge_smoke;
#[path = "modal_smoke.rs"]
mod modal_smoke;
#[path = "notebook_smoke.rs"]
mod notebook_smoke;
#[path = "prediction_smoke.rs"]
pub(super) mod prediction_smoke;
#[path = "profile_smoke.rs"]
pub(super) mod profile_smoke;
#[path = "repl_smoke.rs"]
mod repl_smoke;
#[path = "review_smoke.rs"]
pub(super) mod review_smoke;
#[path = "symbol_context_smoke.rs"]
mod symbol_context_smoke;
#[path = "directory_smoke.rs"]
mod directory_smoke;
#[path = "context_smoke.rs"]
pub(super) mod context_smoke;
#[path = "thinking_smoke.rs"]
mod thinking_smoke;
#[path = "branch_review_smoke.rs"]
mod branch_review_smoke;
#[path = "agent_diagnostics_smoke.rs"]
pub(super) mod agent_diagnostics_smoke;
#[path = "thread_mention_smoke.rs"]
mod thread_mention_smoke;
#[path = "calls_smoke.rs"]
mod calls_smoke;
#[path = "download_smoke.rs"]
mod download_smoke;
#[path = "tree_navigation_smoke.rs"]
mod tree_navigation_smoke;
#[path = "finder_smoke.rs"]
mod finder_smoke;
#[path = "bookmarks_smoke.rs"]
mod bookmarks_smoke;
#[path = "outline_smoke.rs"]
mod outline_smoke;
#[path = "entry_open_smoke.rs"]
mod entry_open_smoke;
#[path = "tab_switcher_smoke.rs"]
mod tab_switcher_smoke;
#[path = "new_thread_smoke.rs"]
mod new_thread_smoke;
#[path = "queue_smoke.rs"]
pub(super) mod queue_smoke;
#[path = "thread_markdown_smoke.rs"]
pub(super) mod thread_markdown_smoke;
#[path = "saved_tool_smoke.rs"]
pub(super) mod saved_tool_smoke;
#[path = "task_smoke.rs"]
pub(super) mod task_smoke;
#[path = "thread_search_smoke.rs"]
pub(super) mod thread_search_smoke;
#[path = "tool_card_smoke.rs"]
pub(super) mod tool_card_smoke;
#[path = "project_diagnostics_smoke.rs"]
pub(super) mod project_diagnostics_smoke;
#[path = "toolchain_smoke.rs"]
mod toolchain_smoke;
