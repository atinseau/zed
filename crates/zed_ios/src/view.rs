use super::*;
const SURFACE: u32 = 0x282c33;
const PANEL: u32 = 0x252930;
const TITLE: u32 = 0x30353e;
const LINE: u32 = 0x1d2026;
const TEXT: u32 = 0xd4dae3;
const MUTED: u32 = 0x9ca5b4;
const BLUE: u32 = 0x82b9f4;
const GREEN: u32 = 0x9ac989;
const SELECT: u32 = 0x36475d;
const ORANGE: u32 = 0xe5ab72;

// Editor consumes the bubbling mouse-down even when focus has not changed.
fn request_keyboard(event: &gpui::MouseDownEvent, window: &mut Window, _: &mut App) {
    if event.button == MouseButton::Left {
        #[cfg(target_env = "sim")]
        workspace_smoke::keyboard_requested();
        window.request_virtual_keyboard();
    }
}

fn row() -> gpui::Div {
    div().flex().items_center()
}
fn icon(name: &str, tint: u32) -> gpui::Svg {
    svg()
        .path(format!("icons/{name}.svg"))
        .size(px(17.))
        .flex_none()
        .text_color(rgb(tint))
}
fn label(text: impl Into<SharedString>) -> gpui::Div {
    div().min_w_0().flex_1().truncate().child(text.into())
}
fn file_icon(name: &str) -> gpui::Svg {
    match name.rsplit('.').next().unwrap_or("") {
        "rs" => icon("file_rust", ORANGE),
        "toml" => icon("file_toml", 0xd98b94),
        "md" => icon("file_markdown", BLUE),
        "js" | "json" | "py" | "yaml" | "yml" => icon("file_code", 0xe5c07b),
        _ => icon("file_code", BLUE),
    }
}
type Cx<'a> = Context<'a, Workspace>;
fn button(
    cx: &Cx,
    id: impl Into<gpui::ElementId>,
    glyph: &str,
    title: &'static str,
    tint: u32,
    action: impl Fn(&mut Workspace, &mut Window, &mut Cx) + 'static,
) -> gpui::AnyElement {
    row()
        .id(id)
        .h(px(40.))
        .min_w(px(40.))
        .px_2()
        .justify_center()
        .gap_1()
        .flex_none()
        .rounded_md()
        .hover(|s| s.bg(rgb(0x414753)))
        .active(|s| s.bg(rgb(SELECT)))
        .text_color(rgb(tint))
        .on_click(cx.listener(move |this, _, w, cx| action(this, w, cx)))
        .when(!glyph.is_empty(), |el| el.child(icon(glyph, tint)))
        .when(!title.is_empty(), |el| el.child(title))
        .into_any_element()
}
impl Workspace {
    pub(super) fn wide(w: &Window) -> bool {
        w.viewport_size().width - w.insets().safe_area.left - w.insets().safe_area.right >= px(650.)
    }
    fn copy_key(&mut self, cx: &mut Cx) {
        match ssh::public_key() {
            Ok(key) => {
                cx.write_to_clipboard(ClipboardItem::new_string(key));
                self.message("Clé publique copiée", false, cx);
            }
            Err(e) => self.message(e.to_string(), true, cx),
        }
    }
    fn panel_view(&self, wide: bool, cx: &Cx) -> gpui::Div {
        let mut header = row()
            .h(px(43.))
            .flex_none()
            .border_b_1()
            .border_color(rgb(LINE))
            .pl_3()
            .pr_1()
            .gap_1();
        let mut list = div()
            .id("items")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .py_1();
        let panel = div()
            .flex()
            .flex_col()
            .bg(rgb(PANEL))
            .border_r_1()
            .border_color(rgb(LINE))
            .when(wide, |d| {
                d.w(px(if self.panel == Panel::Extensions {
                    270.
                } else {
                    214.
                }))
                .flex_none()
            })
            .when(!wide, |d| d.flex_1().min_w_0());
        match self.panel {
            Panel::Extensions => {
                header = header.child(label("Extensions")).child(button(
                    cx,
                    "catalog-search",
                    "magnifying_glass",
                    "",
                    BLUE,
                    |s, w, c| s.present(Form::Extensions, w, c),
                ));
                list = self.extension_list(list, cx);
            }
            Panel::Actions => {
                header = header.child(label("Commandes"));
                for (i, &(caption, name)) in COMMANDS.iter().enumerate() {
                    if name.is_empty() {
                        list = list.child(
                            div()
                                .px_3()
                                .py_2()
                                .text_size(px(12.))
                                .text_color(rgb(MUTED))
                                .child(caption),
                        );
                    } else {
                        let command = row();
                        #[cfg(target_env = "sim")]
                        let command = if self.touch_test && name == "SelectAll" {
                            workspace_smoke::tap_command(command)
                        } else {
                            command
                        };
                        list = list.child(
                            command
                                .id(("command", i))
                                .px_3()
                                .h(px(39.))
                                .hover(|d| d.bg(rgb(SELECT)))
                                .child(label(caption))
                                .on_click(cx.listener(move |s, _, w, c| s.command(name, w, c))),
                        );
                    }
                }
            }
            Panel::Projects => {
                header = header.child(label("Sur mon iPhone"));
                for (i, name) in self.locals.iter().cloned().enumerate() {
                    let selected = self.project.as_ref() == Some(&Project::Local(name.clone()));
                    list = list.child(
                        row()
                            .id(("project", i))
                            .px_3()
                            .h(px(42.))
                            .gap_2()
                            .when(selected, |d| d.bg(rgb(SELECT)))
                            .child(icon("folder", BLUE))
                            .child(label(name.clone()))
                            .child(icon("chevron_right", MUTED))
                            .on_click(cx.listener(move |s, _, w, c| {
                                s.open_project(Project::Local(name.clone()), w, c)
                            })),
                    );
                }
                list = list.child(button(
                    cx,
                    "new-project",
                    "plus",
                    "Nouveau projet",
                    BLUE,
                    |s, w, c| s.present(Form::Project, w, c),
                ));
            }
            Panel::Servers => {
                header = header.child(label("Serveurs SSH"));
                for (i, (r, local)) in self.profiles.rows.iter().cloned().enumerate() {
                    let selected = self.project.as_ref() == Some(&Project::Server(r.clone()));
                    let detail = format!(
                        "{}@{}:{}{}",
                        r.user,
                        r.host,
                        r.port,
                        if r.root == "." { "" } else { &r.root }
                    );
                    let saved = r.clone();
                    let item = row()
                        .id(("remote", i))
                        .flex_1()
                        .min_w_0()
                        .h(px(57.))
                        .gap_2()
                        .child(icon("server", if selected { GREEN } else { MUTED }))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .child(div().truncate().child(r.label.clone()))
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(11.))
                                        .text_color(rgb(MUTED))
                                        .child(detail),
                                ),
                        )
                        .on_click(cx.listener(move |s, _, w, c| {
                            s.open_project(Project::Server(r.clone()), w, c)
                        }));
                    list = list.child(
                        row()
                            .pl_3()
                            .pr_1()
                            .when(selected, |d| d.bg(rgb(SELECT)))
                            .child(item)
                            .when(local, |element| {
                                element.child(button(
                                    cx,
                                    ("forget", i),
                                    "close",
                                    "",
                                    MUTED,
                                    move |workspace, _, cx| workspace.forget_profile(&saved, cx),
                                ))
                            }),
                    );
                }
                list = list
                    .child(button(
                        cx,
                        "new-address",
                        "plus",
                        "Ajouter un serveur",
                        BLUE,
                        |s, w, c| s.present(Form::Address, w, c),
                    ))
                    .child(button(
                        cx,
                        "copy-key",
                        "copy",
                        "Copier la clé publique",
                        TEXT,
                        |s, _, c| s.copy_key(c),
                    ));
            }
            Panel::Files => {
                if !self.dir.is_empty() {
                    header = header.child(button(cx, "up", "arrow_left", "", TEXT, |s, w, c| {
                        s.choose(parent(&s.dir).to_owned(), true, w, c)
                    }));
                }
                header = header
                    .child(label(
                        if self.dir.is_empty() {
                            "Fichiers"
                        } else {
                            leaf(&self.dir)
                        }
                        .to_owned(),
                    ))
                    .child(button(cx, "file", "plus", "", BLUE, |s, w, c| {
                        s.present(Form::File, w, c)
                    }))
                    .child(button(cx, "folder", "folder_add", "", MUTED, |s, w, c| {
                        s.present(Form::Folder, w, c)
                    }));
                for (i, e) in self.entries.iter().enumerate() {
                    let folder = e.folder;
                    let path = join(&self.dir, &e.name);
                    let selected = self.tabs.get(self.active).is_some_and(|t| t.path == path);
                    let dirty = self.tabs.iter().any(|t| t.dirty && t.path == path);
                    list = list.child(
                        row()
                            .id(("entry", i))
                            .h(px(if wide { 35. } else { 44. }))
                            .gap_2()
                            .pr_3()
                            .pl(px(if folder { 9. } else { 34. }))
                            .when(selected, |d| d.bg(rgb(SELECT)))
                            .when(folder, |d| d.child(icon("chevron_right", MUTED)))
                            .child(if folder {
                                icon("folder", MUTED)
                            } else {
                                file_icon(&e.name)
                            })
                            .child(label(e.name.clone()))
                            .when(dirty, |d| d.child("•"))
                            .on_click(
                                cx.listener(move |s, _, w, c| s.choose(path.clone(), folder, w, c)),
                            ),
                    );
                }
                if self.entries.is_empty() {
                    list = list.child(button(
                        cx,
                        "empty-add",
                        "plus",
                        "Créer un fichier",
                        BLUE,
                        |s, w, c| s.present(Form::File, w, c),
                    ));
                }
            }
        }
        if matches!(
            self.panel,
            Panel::Files | Panel::Projects | Panel::Extensions | Panel::Servers
        ) {
            header = header.child(button(
                cx,
                "refresh",
                "refresh_title",
                "",
                MUTED,
                |s, w, c| {
                    match s.panel {
                        Panel::Files => s.choose(s.dir.clone(), true, w, c),
                        Panel::Projects => match storage::local_projects() {
                            Ok(v) => s.locals = v,
                            Err(e) => s.message(e.to_string(), true, c),
                        },
                        Panel::Extensions => s.refresh_extensions(s.market.query.clone(), c),
                        Panel::Servers => s.refresh_profiles(c),
                        Panel::Actions => {}
                    }
                    c.notify();
                },
            ));
        }
        panel.child(header).child(list)
    }
    fn editor_view(
        &self,
        available: gpui::Pixels,
        show_keys: bool,
        tiny: bool,
        cx: &Cx,
    ) -> gpui::Div {
        use theme::ActiveTheme;
        let colors = cx.theme().colors();
        let body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .bg(colors.editor_background)
            .text_color(colors.text);
        let Some(active) = self.tabs.get(self.active) else {
            return body
                .items_center()
                .justify_center()
                .gap_1()
                .child(
                    div().text_size(px(24.)).mb_2().child(
                        self.project
                            .as_ref()
                            .map_or("Zed", Project::name)
                            .to_owned(),
                    ),
                )
                .when(self.project.is_some(), |d| {
                    d.child(button(
                        cx,
                        "welcome-file",
                        "file",
                        "Nouveau fichier",
                        BLUE,
                        |s, w, c| s.present(Form::File, w, c),
                    ))
                })
                .child(button(
                    cx,
                    "welcome-project",
                    "folder_add",
                    "Créer un projet",
                    BLUE,
                    |s, w, c| s.present(Form::Project, w, c),
                ))
                .child(button(
                    cx,
                    "welcome-ssh",
                    "server",
                    "Connexion SSH",
                    TEXT,
                    |s, w, c| s.present(Form::Address, w, c),
                ));
        };
        let mut tabs = row()
            .id("tabs")
            .overflow_x_scroll()
            .h(px(43.))
            .flex_none()
            .bg(rgb(PANEL));
        for (i, t) in self.tabs.iter().enumerate() {
            let current = i == self.active;
            tabs = tabs.child(
                row()
                    .h_full()
                    .flex_none()
                    .bg(if current {
                        colors.editor_background
                    } else {
                        rgb(PANEL).into()
                    })
                    .border_r_1()
                    .border_color(rgb(LINE))
                    .child(
                        row()
                            .id(("tab", i))
                            .pl_3()
                            .h_full()
                            .gap_2()
                            .max_w(px(185.))
                            .text_color(if current {
                                colors.text
                            } else {
                                rgb(MUTED).into()
                            })
                            .child(file_icon(&t.path))
                            .child(div().truncate().child(leaf(&t.path).to_owned()))
                            .on_click(cx.listener(move |s, _, w, c| s.activate(i, w, c))),
                    )
                    .child(button(
                        cx,
                        ("close", i),
                        if t.dirty { "" } else { "close" },
                        if t.dirty { "●" } else { "" },
                        if t.dirty { BLUE } else { MUTED },
                        move |s, w, c| s.close(i, w, c),
                    )),
            );
        }
        let mut tools = row()
            .h(px(43.))
            .flex_none()
            .bg(rgb(TITLE))
            .justify_between()
            .px_1()
            .child(button(cx, "undo", "undo", "", TEXT, |s, w, c| {
                s.edit("undo", w, c)
            }))
            .child(button(cx, "redo", "forward_arrow", "", TEXT, |s, w, c| {
                s.edit("redo", w, c)
            }));
        let is_html = html::matches(&active.path) && self.market.html.is_some();
        let keys = if is_html {
            ["⇥", "<", ">", "/", "=", "\"", "{", "}", ";"]
        } else {
            ["⇥", "{", "}", "[", "]", "(", ")", ";", "="]
        };
        for key in keys
            .into_iter()
            .take((((f32::from(available) - 12.) / 42.) as usize).saturating_sub(3))
        {
            tools = tools.child(button(cx, key, "", key, TEXT, move |s, w, c| {
                s.edit(key, w, c)
            }));
        }
        let mut content = if tiny { body } else { body.child(tabs) };
        if is_html {
            if !self.html_items.is_empty() {
                let mut results = row()
                    .id("html-items")
                    .overflow_x_scroll()
                    .flex_1()
                    .min_w_0();
                for (i, item) in self.html_items.iter().cloned().enumerate() {
                    results = results.child(
                        row()
                            .id(("html-choice", i))
                            .px_3()
                            .flex_none()
                            .h(px(38.))
                            .border_r_1()
                            .border_color(rgb(LINE))
                            .child(item.label.clone())
                            .on_click(
                                cx.listener(move |s, _, w, c| s.choose_html_item(&item, w, c)),
                            ),
                    );
                }
                content = content.child(
                    row()
                        .h(px(40.))
                        .flex_none()
                        .bg(rgb(SELECT))
                        .text_color(rgb(TEXT))
                        .child(results)
                        .child(button(cx, "hide-html", "close", "", TEXT, |s, _, c| {
                            s.html_items.clear();
                            c.notify();
                        })),
                );
            }
        }
        let field = div();
        #[cfg(target_env = "sim")]
        let field = if self.touch_test {
            workspace_smoke::tap_editor(field, active.editor.clone())
        } else {
            field
        };
        content
            .child(
                field
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .capture_any_mouse_down(request_keyboard)
                    .child(active.editor.clone()),
            )
            .when(show_keys, |d| {
                d.child(
                    tools.child(button(cx, "keyboard", "keyboard", "", MUTED, |_, w, _| {
                        w.dismiss_virtual_keyboard()
                    })),
                )
            })
    }

    fn file_menu(
        &self,
        html: bool,
        show_keys: bool,
        max_height: gpui::Pixels,
        cx: &Cx,
    ) -> impl IntoElement {
        let mut menu = div()
            .id("document-options")
            .occlude()
            .w(px(224.))
            .max_h(max_height)
            .overflow_y_scroll()
            .rounded_lg()
            .bg(rgb(TITLE))
            .border_1()
            .border_color(rgb(SELECT))
            .shadow_lg()
            .p_1();
        if let Some(t) = self.tabs.get(self.active) {
            menu = menu.child(
                div()
                    .px_3()
                    .py_2()
                    .truncate()
                    .text_size(px(12.))
                    .text_color(rgb(MUTED))
                    .child(t.path.clone()),
            );
        }
        let mut commands = Vec::new();
        if html {
            commands.push(("complete", "code", "Compléter"));
            commands.push(("check", "check", "Vérifier"));
            if self.market.html.as_ref().is_some_and(|h| h.formatter) {
                commands.push(("format", "text_wrap", "Formater"));
            }
        }
        commands.push(("copy-as", "copy", "Enregistrer sous…"));
        if !show_keys {
            commands.push(("undo", "undo", "Annuler"));
            commands.push(("redo", "forward_arrow", "Rétablir"));
        }
        for (command, glyph, caption) in commands {
            menu = menu.child(
                row()
                    .id(command)
                    .px_3()
                    .gap_3()
                    .h(px(44.))
                    .rounded_md()
                    .when(command == "copy-as" && html, |r| {
                        r.border_t_1().border_color(rgb(SELECT))
                    })
                    .hover(|d| d.bg(rgb(SELECT)))
                    .active(|d| d.bg(rgb(SELECT)))
                    .child(icon(glyph, if command == "complete" { BLUE } else { TEXT }))
                    .child(caption)
                    .on_click(cx.listener(move |s, _, w, c| {
                        s.file_menu_open = false;
                        match command {
                            "copy-as" => s.present(Form::Copy, w, c),
                            "undo" | "redo" => s.edit(command, w, c),
                            _ => s.html_command(command, w, c),
                        }
                        c.notify();
                    })),
            );
        }
        menu
    }
    fn command(&mut self, name: &str, w: &mut Window, cx: &mut Cx) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let hidden = self.compact_panel;
        self.compact_panel = false;
        self.focus(w, cx);
        match editor_action(name, cx) {
            Ok(action) if hidden => self.pending_command = Some((tab.editor.clone(), action)),
            Ok(action) => w.dispatch_action(action, cx),
            Err(e) => self.message(e.to_string(), true, cx),
        }
        cx.notify();
    }
    fn edit(&mut self, action: &str, w: &mut Window, cx: &mut Cx) {
        if let Some(t) = self.tabs.get(self.active) {
            self.focus(w, cx);
            t.editor.update(cx, |ed, c| match action {
                "undo" => ed.undo(&Undo, w, c),
                "redo" => ed.redo(&Redo, w, c),
                "⇥" => ed.tab(&Tab, w, c),
                _ => ed.replace_text_in_range(None, action, w, c),
            });
        }
    }
    fn form_view(&self, form: &Form, cx: &Cx) -> gpui::Div {
        let mut prompt = div().flex_none().bg(rgb(PANEL)).p_2();
        let confirm = match form {
            Form::Discard(_, path) => {
                prompt = prompt.child(format!(
                    "Fermer {} sans enregistrer les modifications ?",
                    leaf(path)
                ));
                "Abandonner les modifications"
            }
            Form::Trust(remote, key) => {
                prompt = prompt
                    .child(format!("Vérifiez l’empreinte de {}", remote.endpoint()))
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(BLUE))
                            .child(key.clone()),
                    );
                "Faire confiance"
            }
            Form::Address => "Connexion",
            Form::Find => "Suivant",
            Form::Extensions => "Chercher",
            Form::Copy
                if self
                    .tabs
                    .get(self.active)
                    .is_some_and(|tab| tab.dirty && tab.mixed_endings()) =>
            {
                "Copier en LF"
            }
            Form::Copy => "Copier",
            _ => "Créer",
        };
        let mut bar = row().gap_2();
        if !matches!(form, Form::Trust(..) | Form::Discard(..)) {
            bar = bar.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .p_2()
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(BLUE))
                    .bg(rgb(SURFACE))
                    .capture_any_mouse_down(request_keyboard)
                    .child(self.input.clone()),
            );
        }
        prompt.child(
            bar.child(button(cx, "ok", "check", confirm, BLUE, |s, w, c| {
                s.submit(w, c)
            }))
            .child(button(cx, "cancel", "close", "", MUTED, |s, w, c| {
                s.dismiss(w, c)
            })),
        )
    }
    fn navigation(
        &self,
        width: Option<gpui::Pixels>,
        visible: bool,
        short: bool,
        cx: &Cx,
    ) -> gpui::Div {
        let mut strip = div().flex().flex_none().items_center().bg(rgb(PANEL));
        strip = if let Some(width) = width {
            strip
                .flex_col()
                .w(width)
                // Keep the first touch target clear of the Duo clock and radio indicators.
                .pt(px(if short { 160. } else { 166. }))
                .gap(px(if short { 3. } else { 8. }))
        } else {
            strip.h(px(60.)).justify_around()
        };
        for (page, id, glyph, text) in [
            (Panel::Projects, "projects", "folder", "Projets"),
            (Panel::Files, "files", "file_tree", "Fichiers"),
            (Panel::Extensions, "extensions", "blocks", "Extensions"),
            (Panel::Servers, "servers", "server", "SSH"),
            (Panel::Actions, "actions", "command", "Actions"),
        ] {
            if (page == Panel::Files && self.project.is_none())
                || (page == Panel::Actions && self.tabs.is_empty())
            {
                continue;
            }
            let selected = visible && self.panel == page;
            strip = strip.child(
                div()
                    .id(id)
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .rounded_lg()
                    .gap_1()
                    .min_w_0()
                    .w(px(68.))
                    .h(px(if short { 48. } else { 54. }))
                    .text_size(px(11.))
                    .text_color(rgb(if selected { BLUE } else { MUTED }))
                    .when(selected, |d| d.bg(rgb(SELECT)))
                    .child(icon(glyph, if selected { BLUE } else { TEXT }))
                    .child(text)
                    .on_click(cx.listener(move |s, _, w, c| s.toggle(page, w, c))),
            );
        }
        strip
    }
}
impl Render for Workspace {
    fn render(&mut self, w: &mut Window, cx: &mut Cx) -> impl IntoElement {
        let safe = w.insets().safe_area;
        let keyboard = keyboard_area(w);
        let width = w.viewport_size().width - safe.left - safe.right;
        let height = w.viewport_size().height - safe.top - safe.bottom.max(keyboard);
        let wide = Self::wide(w);
        #[cfg(target_env = "sim")]
        let wide = wide && !self.touch_test;
        let show_panel = if wide {
            self.sidebar
        } else {
            self.compact_panel || self.tabs.is_empty()
        };
        let rail = (safe.left.max(safe.right) >= px(70.)) && height >= px(425.);
        let top_nav = !rail && safe.top >= px(64.) && width >= px(535.);
        if rail || top_nav {
            self.menu_open = false;
        }
        let tiny = height < px(290.);
        let left_rail = rail && safe.left > safe.right;
        let right_rail = rail && !left_rail;
        let compact = height < px(385.);
        let header_height = px(if compact { 40. } else { 46. });
        let show_keys = keyboard > safe.bottom + px(60.);
        let file_visible = !self.tabs.is_empty() && (wide || !show_panel) && self.form.is_none();
        let html_active = self.market.html.is_some()
            && self
                .tabs
                .get(self.active)
                .is_some_and(|t| html::matches(&t.path));
        // The compact panel replaced the editor in the dispatch tree. Target
        // the original editor only once it has been painted again.
        if let Some((editor, action)) = self.pending_command.take()
            && file_visible
            && self
                .tabs
                .get(self.active)
                .is_some_and(|tab| tab.editor == editor)
        {
            w.on_next_frame(move |window, cx| {
                let focus = editor.focus_handle(cx);
                if focus.is_focused(window) {
                    focus.dispatch_action(action.as_ref(), window, cx);
                }
            });
        }
        if !file_visible {
            self.file_menu_open = false;
        }
        let mut top = row()
            .flex_none()
            .h(header_height)
            .pl(px(14.))
            .pr_2()
            .bg(rgb(TITLE))
            .border_b_1()
            .border_color(rgb(LINE));
        if !rail && !top_nav {
            top = top.child(button(
                cx,
                "menu",
                if self.menu_open { "close" } else { "menu" },
                "",
                TEXT,
                |s, w, c| {
                    s.menu_open = !s.menu_open;
                    w.dismiss_virtual_keyboard();
                    c.notify();
                },
            ));
        }
        if !wide && show_panel && !self.tabs.is_empty() {
            top = top.child(button(
                cx,
                "back-editor",
                "arrow_left",
                "Éditeur",
                BLUE,
                |s, w, c| {
                    s.compact_panel = false;
                    s.menu_open = false;
                    s.focus(w, c);
                    c.notify();
                },
            ));
        }
        top = top.child(
            row()
                .pl_2()
                .flex_1()
                .min_w_0()
                .gap_2()
                .child(icon(
                    if matches!(self.project, Some(Project::Server(_))) {
                        "server"
                    } else {
                        "folder_open"
                    },
                    BLUE,
                ))
                .child(label(
                    if tiny
                        && !show_panel
                        && let Some(t) = self.tabs.get(self.active)
                    {
                        t.path.clone()
                    } else {
                        self.project
                            .as_ref()
                            .map_or("Zed", Project::name)
                            .to_owned()
                    },
                )),
        );
        if let Some(t) = self.tabs.get(self.active)
            && file_visible
        {
            top = top
                .child(button(
                    cx,
                    "search",
                    "magnifying_glass",
                    if width >= px(540.) { "Chercher" } else { "" },
                    TEXT,
                    |s, w, c| s.present(Form::Find, w, c),
                ))
                .child(button(
                    cx,
                    "write",
                    if t.dirty { "download" } else { "check" },
                    if width >= px(540.) { "Enregistrer" } else { "" },
                    if t.dirty && !self.busy { BLUE } else { MUTED },
                    |s, w, c| s.save(w, c),
                ));
        }
        let inline_notice = !self.error && width >= px(800.) && self.form.is_none();
        if !self.notice.is_empty() && inline_notice {
            top = top.child(
                div()
                    .px_2()
                    .max_w(px(220.))
                    .truncate()
                    .text_color(rgb(BLUE))
                    .child(self.notice.clone()),
            );
        }
        if file_visible && let Some(t) = self.tabs.get(self.active) {
            let language = if html_active {
                "HTML"
            } else {
                languages::name(&t.path)
            };
            let color = if self.file_menu_open { BLUE } else { TEXT };
            top = top.child(
                row()
                    .id("file-menu")
                    .px_2()
                    .gap_1()
                    .h(px(40.))
                    .flex_none()
                    .rounded_md()
                    .when(self.file_menu_open, |d| d.bg(rgb(SELECT)))
                    .text_color(rgb(color))
                    .child(language)
                    .child(icon(
                        if self.file_menu_open {
                            "chevron_up"
                        } else {
                            "chevron_down"
                        },
                        color,
                    ))
                    .on_click(cx.listener(|s, _, _, c| {
                        s.menu_open = false;
                        s.file_menu_open = !s.file_menu_open;
                        c.notify();
                    })),
            );
        }
        let mut center = div().flex().flex_1().min_h_0();
        if self.form.is_none() && show_panel {
            center = center.child(self.panel_view(wide, cx));
        }
        if self.form.is_none() && (wide || !show_panel) {
            center = center.child(self.editor_view(
                width
                    - if wide && show_panel {
                        px(if self.panel == Panel::Extensions {
                            270.
                        } else {
                            214.
                        })
                    } else {
                        px(0.)
                    },
                show_keys,
                tiny,
                cx,
            ));
        }
        let mut surface = div().flex().flex_col().flex_1().min_w_0().child(top);
        if !rail && !top_nav && self.menu_open {
            surface = surface.child(self.navigation(None, show_panel, false, cx));
        }
        if let Some(form) = &self.form {
            surface = surface.child(self.form_view(form, cx));
        }
        if !self.notice.is_empty() && !inline_notice {
            surface = surface.child(
                div()
                    .flex_none()
                    .px_3()
                    .py_1()
                    .bg(rgb(SELECT))
                    .text_color(rgb(if self.error { 0xffb3ae } else { BLUE }))
                    .child(self.notice.clone()),
            );
        }
        if self.form.is_none() {
            surface = surface.child(center);
        }

        if top_nav {
            surface = div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(
                    row()
                        .h(safe.top)
                        .flex_none()
                        .pl_4()
                        .child(self.navigation(None, show_panel, false, cx).w(px(380.))),
                )
                .child(surface);
        }
        div()
            .size_full()
            .flex()
            .bg(rgb(PANEL))
            .text_size(px(14.))
            .text_color(rgb(TEXT))
            .pt(if top_nav { px(0.) } else { safe.top })
            .pb(safe.bottom.max(keyboard))
            .on_action(cx.listener(|s, _: &SaveFile, w, c| s.save(w, c)))
            .on_action(cx.listener(|s, _: &FindText, w, c| s.present(Form::Find, w, c)))
            .on_action(cx.listener(|s, _: &NewFile, w, c| {
                s.present(
                    if s.project.is_some() {
                        Form::File
                    } else {
                        Form::Project
                    },
                    w,
                    c,
                )
            }))
            .on_action(cx.listener(|s, _: &ShowProjects, w, c| s.toggle(Panel::Projects, w, c)))
            .on_action(cx.listener(|s, _: &ShowActions, w, c| s.toggle(Panel::Actions, w, c)))
            .on_action(cx.listener(|s, _: &ShowServers, w, c| s.toggle(Panel::Servers, w, c)))
            .capture_key_down(cx.listener(|s, e: &gpui::KeyDownEvent, w, c| {
                if s.file_menu_open {
                    s.file_menu_open = false;
                    c.notify();
                    if e.keystroke.key == "escape" {
                        c.stop_propagation();
                        return;
                    }
                }
                if s.form.is_some() && !matches!(s.form, Some(Form::Discard(..) | Form::Trust(..)))
                {
                    match e.keystroke.key.as_str() {
                        "enter" => {
                            c.stop_propagation();
                            s.submit(w, c)
                        }
                        "escape" => {
                            c.stop_propagation();
                            s.dismiss(w, c)
                        }
                        _ => {}
                    }
                }
            }))
            .child(if left_rail {
                self.navigation(Some(safe.left), show_panel, height < px(470.), cx)
            } else {
                div().w(safe.left).flex_none()
            })
            .child(surface)
            .child(if right_rail {
                self.navigation(Some(safe.right), show_panel, height < px(470.), cx)
            } else {
                div().w(safe.right).flex_none()
            })
            .when(self.file_menu_open, |root| {
                root.child(
                    div()
                        .id("close-document-options")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_click(cx.listener(|s, _, _, c| {
                            s.file_menu_open = false;
                            c.notify();
                        })),
                )
                .child(
                    div()
                        .absolute()
                        .right(safe.right + px(8.))
                        .top(safe.top + header_height + px(4.))
                        .child(self.file_menu(
                            html_active,
                            show_keys,
                            (height - header_height - px(12.)).max(px(44.)),
                            cx,
                        )),
                )
            })
    }
}

// On a Duo fold UIKit can report a keyboard notification for the outgoing
// display. The input guide belongs to our actual view, in its own coordinates.
fn keyboard_area(w: &Window) -> gpui::Pixels {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(handle) = HasWindowHandle::window_handle(w) else {
        return w.insets().ime.bottom;
    };
    let RawWindowHandle::UiKit(handle) = handle.as_raw() else {
        return w.insets().ime.bottom;
    };
    // SAFETY: GPUI lends its UIView to the render callback on the main thread.
    // The reference never escapes this function or outlives the window.
    let view = unsafe { handle.ui_view.cast::<objc2_ui_kit::UIView>().as_ref() };
    px(view.keyboardLayoutGuide().layoutFrame().size.height as f32)
}

pub(super) const COMMANDS: &[(&str, &str)] = &[
    ("Sélection", ""),
    ("Tout sélectionner", "SelectAll"),
    ("Sélectionner la ligne", "SelectLine"),
    ("Occurrence suivante", "SelectNext"),
    ("Étendre la sélection", "SelectLargerSyntaxNode"),
    ("Réduire la sélection", "SelectSmallerSyntaxNode"),
    ("Édition", ""),
    ("Couper", "Cut"),
    ("Copier", "Copy"),
    ("Coller", "Paste"),
    ("Commenter / décommenter", "ToggleComments"),
    ("Indenter", "Tab"),
    ("Désindenter", "Outdent"),
    ("Dupliquer la ligne", "DuplicateLineDown"),
    ("Déplacer vers le haut", "MoveLineUp"),
    ("Déplacer vers le bas", "MoveLineDown"),
    ("Supprimer la ligne", "DeleteLine"),
    ("Affichage", ""),
    ("Retour à la ligne", "ToggleSoftWrap"),
    ("Replier / déplier", "ToggleFold"),
    ("Tout replier", "FoldAll"),
    ("Tout déplier", "UnfoldAll"),
];

pub(super) fn editor_action(name: &str, cx: &App) -> Result<Box<dyn gpui::Action>> {
    let options = match name {
        "ToggleComments" => {
            Some(serde_json::json!({"advance_downwards":false,"comment_empty_lines":true}))
        }
        "SelectNext" => Some(serde_json::json!({"replace_newest":false})),
        _ => None,
    };
    Ok(cx.build_action(&format!("editor::{name}"), options)?)
}
impl Workspace {
    fn extension_list(
        &self,
        mut list: gpui::Stateful<gpui::Div>,
        cx: &Cx,
    ) -> gpui::Stateful<gpui::Div> {
        use theme::ActiveTheme;
        let active = &cx.theme().name;
        let market = &self.market;
        let heading = |caption: String| {
            div()
                .pl_3()
                .py_2()
                .text_size(px(12.))
                .text_color(rgb(MUTED))
                .child(caption)
        };
        list = list.child(
            row()
                .pl_3()
                .pr_1()
                .gap_1()
                .child(label(active.clone()).text_color(rgb(BLUE)))
                .when(active.as_ref() != "One Dark", |d| {
                    d.child(button(
                        cx,
                        "default-theme",
                        "undo",
                        "One Dark",
                        MUTED,
                        |s, _, c| {
                            if let Err(e) = s.choose_theme("One Dark", c) {
                                s.message(e.to_string(), true, c);
                            }
                        },
                    ))
                }),
        );
        if !market.status.is_empty() {
            list = list.child(
                div()
                    .px_3()
                    .py_2()
                    .text_size(px(13.))
                    .text_color(rgb(if market.pending { BLUE } else { ORANGE }))
                    .child(market.status.clone()),
            );
        }
        if !market.installed.is_empty() {
            list = list.child(heading(format!("Installées · {}", market.installed.len())));
        }
        for (i, (id, ext)) in market.installed.iter().enumerate() {
            let expanded = market.expanded.as_ref() == Some(id);
            let name = id.clone();
            list = list.child(
                row()
                    .id(("installed", i))
                    .px_2()
                    .h(px(43.))
                    .gap_1()
                    .child(icon(
                        if expanded {
                            "chevron_down"
                        } else {
                            "chevron_right"
                        },
                        MUTED,
                    ))
                    .child(label(ext.name.clone()))
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(MUTED))
                            .child(ext.version.clone()),
                    )
                    .on_click(cx.listener(move |s, _, _, c| {
                        s.market.expanded = if expanded { None } else { Some(name.clone()) };
                        c.notify();
                    })),
            );
            if expanded {
                for (j, variant) in ext.variants.iter().enumerate() {
                    let current = active == variant;
                    let name = variant.clone();
                    list = list.child(
                        row()
                            .id(("variant", j))
                            .pl_3()
                            .pr_2()
                            .h(px(38.))
                            .gap_1()
                            .when(current, |d| d.bg(rgb(SELECT)).child(icon("check", GREEN)))
                            .child(label(name.clone()).text_size(px(13.)))
                            .on_click(cx.listener(move |s, _, _, c| {
                                if let Err(e) = s.choose_theme(&name, c) {
                                    s.message(e.to_string(), true, c);
                                }
                            })),
                    );
                }
                if id == "html" {
                    list = list.child(
                        div()
                            .px_3()
                            .py_2()
                            .text_color(rgb(GREEN))
                            .text_size(px(12.))
                            .child("HTML actif · WebAssembly · Service local"),
                    );
                }
                let name = id.clone();
                list = list.child(button(
                    cx,
                    "remove-theme",
                    "trash",
                    "Désinstaller",
                    MUTED,
                    move |s, _, c| {
                        if let Err(e) = s.remove_extension(&name, c) {
                            s.message(e.to_string(), true, c);
                        }
                    },
                ));
            }
        }
        if !market.query.is_empty() {
            list = list.child(button(
                cx,
                "all-themes",
                "arrow_left",
                "Catalogue Zed",
                BLUE,
                |s, _, c| s.refresh_extensions(String::new(), c),
            ));
        }
        let title = if market.query.is_empty() {
            "Catalogue Zed"
        } else {
            market.query.as_str()
        };
        list = list.child(heading(format!("{title} · {}", market.items.len())));
        for (i, item) in market.items.iter().take(market.shown).enumerate() {
            if market.installed.contains_key(item.id.as_ref()) {
                continue;
            }
            let compatible = market::supported(item);
            let mut cell = row()
                .pl_3()
                .pr_1()
                .gap_1()
                .h(px(60.))
                .border_t_1()
                .border_color(rgb(LINE))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().child(item.manifest.name.clone()))
                        .child(
                            div()
                                .truncate()
                                .text_size(px(11.))
                                .text_color(rgb(MUTED))
                                .child(if compatible && item.id.as_ref() == "html" {
                                    "Langage · WebAssembly".to_owned()
                                } else if compatible {
                                    format!(
                                        "v{}  ·  {} téléchargements",
                                        item.manifest.version, item.download_count
                                    )
                                } else {
                                    "Non compatible avec ce port iOS".to_owned()
                                }),
                        ),
                );
            if compatible {
                let item = item.clone();
                cell = cell.child(button(
                    cx,
                    ("install", i),
                    "download",
                    "Installer",
                    if market.pending { MUTED } else { BLUE },
                    move |s, _, c| s.install_extension(item.clone(), c),
                ));
            }
            list = list.child(cell);
        }
        if market.items.len() > market.shown {
            list = list.child(button(
                cx,
                "more",
                "chevron_down",
                "Afficher la suite",
                BLUE,
                |s, _, c| {
                    s.market.shown += 20;
                    c.notify();
                },
            ));
        }
        list
    }
}
