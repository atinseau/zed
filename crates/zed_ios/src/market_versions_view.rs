use super::*;

impl Workspace {
    pub(super) fn version_panel(&self, panel: gpui::Div, header: gpui::Div, cx: &Cx) -> gpui::Div {
        let Some(list) = &self.market.versions else {
            return panel;
        };
        let title = header
            .child(button(
                cx,
                "back-versions",
                "arrow_left",
                "",
                BLUE,
                |w, _, cx| {
                    w.market.versions = None;
                    cx.notify();
                },
            ))
            .child(label(list.name.clone()))
            .when(!self.market.pending && !list.items.is_empty(), |header| {
                header.child(button(
                    cx,
                    "filter-versions",
                    "magnifying_glass",
                    "",
                    BLUE,
                    |w, win, cx| {
                        let initial = w.market.versions.as_ref().map(|list| list.filter.clone());
                        w.present_with_text(Form::ExtensionVersion, initial, win, cx);
                    },
                ))
            });
        #[cfg(target_env = "sim")]
        let title = smoke::market_update_smoke::locate(title, "filter");
        let text = if matches!(self.form, Some(Form::ExtensionVersion)) {
            self.input.read(cx).text(cx)
        } else {
            list.filter.clone()
        };
        let filter = text
            .trim()
            .trim_start_matches(['v', 'V'])
            .to_ascii_lowercase();
        let mut rows=div().id("extension-versions").flex_1().min_h_0().overflow_y_scroll().px_3()
            .child(div().py_2().text_size(px(13.)).text_color(rgb(MUTED))
                .child("Choisir une version désactive les mises à jour automatiques de cette extension."));
        if let Some(message) = &list.error {
            rows = rows.child(div().py_2().text_color(rgb(ORANGE)).child(message.clone()));
            if !self.market.pending {
                let id = list.id.clone();
                let name = list.name.clone();
                rows = rows.child(button(
                    cx,
                    "retry-versions",
                    "refresh_title",
                    "Réessayer",
                    BLUE,
                    move |w, _, cx| w.show_versions(id.clone(), name.clone(), cx),
                ));
            }
        }
        if self.market.pending {
            rows = rows.child(div().py_2().text_color(rgb(MUTED)).child(
                if list.items.is_empty() {
                    "Chargement des versions…"
                } else {
                    "Installation…"
                },
            ));
        }
        if !text.is_empty() {
            rows = rows.child(row().child(label(text).text_color(rgb(BLUE))).child(button(
                cx,
                "clear-version-filter",
                "close",
                "",
                TEXT,
                |w, _, cx| {
                    if let Some(list) = w.market.versions.as_mut() {
                        list.filter.clear();
                        cx.notify();
                    }
                },
            )));
        }
        let installed = self.market.installed.get(&list.id);
        let mut matched = false;
        for (index, item) in list.items.iter().enumerate() {
            let version = item.manifest.version.as_ref();
            if !version.to_ascii_lowercase().contains(&filter) {
                continue;
            }
            matched = true;
            let current = installed.is_some_and(|entry| entry.version == version);
            let mut line = row()
                .gap_1()
                .min_h(px(55.))
                .border_t_1()
                .border_color(rgb(LINE))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().child(format!("v{version}")))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(MUTED))
                                .child(item.published_at.format("%d/%m/%Y").to_string()),
                        ),
                );
            if current {
                line = line.child(icon("check", GREEN)).child("Installée");
            } else if !market::supported(item) {
                line = line.child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(MUTED))
                        .child("Incompatible"),
                );
            } else if !self.market.pending && self.market.preferences.is_some() {
                let selected = item.clone();
                line = line.child(button(
                    cx,
                    ("pin-release", index),
                    "download",
                    "Installer",
                    BLUE,
                    move |w, _, cx| w.choose_version(selected.clone(), cx),
                ));
            }
            #[cfg(target_env = "sim")]
            let line = if version == "0.2.26" {
                smoke::market_update_smoke::locate(line, "previous")
            } else {
                line
            };
            rows = rows.child(line);
        }
        if !matched && !filter.is_empty() {
            rows = rows.child("Aucune version correspondante");
        }
        panel.child(title).child(rows)
    }
}
