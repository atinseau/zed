use super::*;
use crate::project_search::hash;
use gpui::EntityId;

#[derive(Clone, Deserialize, Serialize)]
pub(in crate::ios) struct Node {
    pub path: String,
    start: usize,
    hash: [u8; 32],
}

#[derive(Deserialize)]
pub(super) struct Edge {
    pub name: String,
    count: usize,
    pub node: Node,
}

impl Edge {
    pub fn caption(&self) -> String {
        if self.count > 1 {
            format!("{} · {} appels", self.name, self.count)
        } else {
            self.name.clone()
        }
    }
}

#[derive(Clone)]
struct Level {
    root: Node,
    method: Method,
    filter: String,
    selection: usize,
}

pub(in crate::ios) struct Trail {
    origin: EntityId,
    offset: usize,
    server: &'static str,
    inputs: BTreeMap<String, [u8; 32]>,
    stack: Vec<Level>,
}

impl Trail {
    fn current(&self, workspace: &Workspace, cx: &App) -> bool {
        workspace.navigation_server() == Some(self.server)
            && workspace.tabs.get(workspace.active).is_some_and(|tab| {
                tab.editor.entity_id() == self.origin && cursor(tab, cx) == self.offset
            })
            && self.inputs == diagnostics::inputs(workspace, self.server, cx)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::ios) enum Step {
    Reverse,
    Child,
    Parent,
    Adjacent,
}

pub(in crate::ios) struct Jump {
    destination: project_find::Destination,
    adjacent: bool,
    trail: Trail,
}

impl Jump {
    pub(in crate::ios) fn matches(&self, path: &str) -> bool {
        self.destination.path == path
    }
}

fn validate(report: &Report, server: &str) -> Result<()> {
    ensure!(
        report.server == server && report.hits.len() <= 300,
        "Réponse inattendue du serveur de langage"
    );
    let check = |node: &Node| -> Result<()> {
        storage::validate(&node.path)?;
        ensure!(
            server_name(&node.path) == Some(server),
            "Déclaration invalide"
        );
        Ok(())
    };
    check(
        report
            .root
            .as_ref()
            .context("Mettez à jour le compagnon Ce Mac")?,
    )?;
    for hit in &report.hits {
        storage::validate(&hit.path)?;
        ensure!(
            server_name(&hit.path) == Some(server) && hit.start <= hit.end && hit.line > 0,
            "Site d’appel invalide"
        );
        let edge = hit.call.as_ref().context("Appel manquant")?;
        ensure!(
            edge.count > 0 && edge.name.len() <= 1024,
            "Nom ou nombre d’appels invalide"
        );
        check(&edge.node)?;
    }
    Ok(())
}

impl Lookup {
    pub(in crate::ios) fn has_parent(&self) -> bool {
        self.calls.as_ref().is_some_and(|c| !c.stack.is_empty())
    }
    pub(in crate::ios) fn call_detail(&self, id: usize) -> Option<String> {
        let hit = self.report.as_ref()?.hits.get(id)?;
        let edge = hit.call.as_ref()?;
        if hit.path != edge.node.path {
            Some(format!("{} → {}", hit.path, edge.node.path))
        } else {
            Some(hit.path.clone())
        }
    }
}

impl Workspace {
    pub(in crate::ios) fn begin_hierarchy(
        &mut self,
        request: Request,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(server) = self.navigation_server() else {
            return;
        };
        let mut picker =
            symbols::Picker::lookup((self.sidebar, self.compact_panel), request.method);
        if let Some(lookup) = picker.lookup.as_mut() {
            lookup.calls = Some(Trail {
                origin: self.tabs[self.active].editor.entity_id(),
                offset: request.offset,
                server,
                inputs: diagnostics::inputs(self, server, cx),
                stack: Vec::new(),
            });
        }
        self.symbols = Some(picker);
        self.sidebar = true;
        self.compact_panel = true;
        self.present(Form::Symbols, win, cx);
        self.query_calls(request, None, win, cx);
    }

    pub(in crate::ios) fn call_step(
        &mut self,
        step: Step,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self
            .symbols
            .as_ref()
            .filter(|s| !s.pending && s.input == self.input.read(cx).text(cx))
        else {
            return;
        };
        if step == Step::Adjacent {
            return self.open_call(state.selected, true, win, cx);
        }
        let Some(lookup) = state.lookup.as_ref() else {
            return;
        };
        let Some(trail) = &lookup.calls else { return };
        if !trail.current(self, cx) {
            self.reject_calls(cx);
            return;
        }
        let Some(report) = &lookup.report else { return };
        let Some(root) = report.root.clone() else {
            return;
        };
        let (method, node) = match step {
            Step::Reverse => (
                if lookup.method == Method::IncomingCalls {
                    Method::OutgoingCalls
                } else {
                    Method::IncomingCalls
                },
                root,
            ),
            Step::Parent => {
                let Some(level) = trail.stack.last() else {
                    return;
                };
                (level.method, level.root.clone())
            }
            Step::Child => {
                let Some(edge) = state
                    .rows
                    .get(state.selected)
                    .and_then(|row| report.hits.get(row.id))
                    .and_then(|hit| hit.call.as_ref())
                else {
                    return;
                };
                (lookup.method, edge.node.clone())
            }
            Step::Adjacent => return,
        };
        let mut request = self.navigation_request(method, trail.server, trail.offset, cx);
        request.call_root = Some(node);
        self.query_calls(request, Some(step), win, cx);
    }

    fn reject_calls(&mut self, cx: &mut Context<Self>) {
        if let Some(state) = &mut self.symbols {
            state.message = "Brouillon modifié · Relancez la hiérarchie".into();
            state.pending = false;
            state.rows.clear();
            if let Some(lookup) = state.lookup.as_mut() {
                lookup.report = None;
            }
            cx.notify();
        }
    }

    fn query_calls(
        &mut self,
        request: Request,
        step: Option<Step>,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(Project::Server(remote)) = self.project.clone() else {
            return;
        };
        let Some(state) = &mut self.symbols else {
            return;
        };
        let Some(trail) = state.lookup.as_ref().and_then(|l| l.calls.as_ref()) else {
            return;
        };
        let server = trail.server;
        let method = request.method;
        let owner = self.input.entity_id();
        state.pending = true;
        state.message.clear();
        cx.notify();
        let task = cx.background_spawn(async move {
            let Reply::Navigation(report) =
                storage::paired_request(&remote, ssh::PairedRequest::Navigation(request))?
            else {
                anyhow::bail!("Connexion Ce Mac non vérifiée");
            };
            validate(&report, server)?;
            anyhow::Ok(report)
        });
        cx.spawn_in(win, async move |view, cx| {
            let result = task.await;
            if let Err(error) = view.update_in(cx, |w, win, cx| {
                if !matches!(w.form, Some(Form::Symbols)) || w.input.entity_id() != owner {
                    return;
                }
                if !w
                    .symbols
                    .as_ref()
                    .and_then(|s| s.lookup.as_ref()?.calls.as_ref())
                    .is_some_and(|t| t.current(w, cx))
                {
                    return w.reject_calls(cx);
                }
                let Some(state) = w.symbols.as_mut() else {
                    return;
                };
                let Some(lookup) = state.lookup.as_mut() else {
                    return;
                };
                let Some(trail) = lookup.calls.as_mut() else {
                    return;
                };
                state.pending = false;
                cx.notify();
                let report = match result {
                    Ok(report) => report,
                    Err(error) => {
                        state.message = error.to_string();
                        return;
                    }
                };
                let mut restore = None;
                if step == Some(Step::Child)
                    && let Some(root) = lookup.report.as_ref().and_then(|r| r.root.clone())
                {
                    trail.stack.push(Level {
                        root,
                        method: lookup.method,
                        filter: state.input.clone(),
                        selection: state.selected,
                    });
                } else if step == Some(Step::Parent) {
                    restore = trail.stack.pop();
                }
                lookup.method = method;
                lookup.report = Some(report);
                if step.is_some() {
                    let filter = restore
                        .as_ref()
                        .map(|l| l.filter.clone())
                        .unwrap_or_default();
                    w.input.update(cx, |e, cx| e.set_text(filter, win, cx));
                }
                w.filter_symbols(cx);
                if let Some(level) = restore
                    && let Some(s) = w.symbols.as_mut()
                    && level.selection < s.rows.len()
                {
                    s.selected = level.selection;
                    s.scroll
                        .scroll_to_item(s.selected, gpui::ScrollStrategy::Nearest);
                }
            }) {
                eprintln!("Hiérarchie fermée · {error}");
            }
        })
        .detach();
    }

    pub(in crate::ios) fn open_call(
        &mut self,
        index: usize,
        adjacent: bool,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self
            .symbols
            .as_mut()
            .filter(|s| !s.pending && s.input == self.input.read(cx).text(cx))
        else {
            return;
        };
        let Some(lookup) = state.lookup.as_mut() else {
            return;
        };
        let Some(destination) = state
            .rows
            .get(index)
            .and_then(|row| lookup.destination(row.id))
        else {
            return;
        };
        let Some(trail) = lookup.calls.take() else {
            return;
        };
        self.dismiss(win, cx);
        let path = destination.path.clone();
        let jump = Jump {
            destination,
            adjacent,
            trail,
        };
        if self.tabs.iter().any(|t| t.path == path) {
            self.finish_call(jump, None, win, cx);
        } else if let Some(project) = self.project.clone() {
            self.start(
                project,
                path,
                Operation::Read,
                Some(Completion::Call(Box::new(jump))),
                win,
                cx,
            );
        }
    }

    pub(in crate::ios) fn finish_call(
        &mut self,
        jump: Jump,
        prepared: Option<PreparedText>,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Jump {
            destination,
            adjacent,
            trail,
        } = jump;
        let index = self
            .tabs
            .iter()
            .position(|tab| tab.path == destination.path);
        let text = index
            .map(|i| self.tabs[i].editor.read(cx).text(cx))
            .or_else(|| prepared.as_ref().map(|p| p.normalized.to_string()));
        if !trail.current(self, cx)
            || !text.is_some_and(|t| {
                hash(&t) == destination.hash && t.get(destination.range.clone()).is_some()
            })
        {
            self.message("Appel périmé · Relancez la hiérarchie", true, cx);
            return;
        }
        if let Some(index) = index {
            if index == self.active {
                self.record_location(cx)
            }
            self.activate(index, win, cx);
        } else if let Some(prepared) = prepared {
            self.open_file(destination.path.clone(), prepared, win, cx);
        }
        if adjacent {
            let direction = if self.wide_layout(win) {
                workspace::SplitDirection::Right
            } else {
                workspace::SplitDirection::Down
            };
            self.split_entry(direction, trail.origin, win, cx);
            self.dismiss_after_open(self.tabs[self.active].editor.entity_id(), win, cx);
        }
        self.reveal_hit(&destination, win, cx);
    }
}
