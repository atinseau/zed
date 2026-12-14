//! Local, scoped agent conversations and explicitly deferred review patches.
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use sqlez::connection::Connection;
use std::{
    fs,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};
use uuid::Uuid;

pub const PAGE: usize = 20;
pub const MAX_TURNS: usize = 100;
pub const MAX_PROMPT: usize = 32 * 1024;

pub fn validate_prompt(text: &str) -> anyhow::Result<()> {
    anyhow::ensure!(!text.trim().is_empty(), "Saisissez une demande");
    anyhow::ensure!(
        text.len() <= MAX_PROMPT,
        "Demande trop longue · 32 Kio maximum"
    );
    Ok(())
}
pub fn scope(project: &str, url: &str, model: &str) -> String {
    let mut hash = Sha256::new();
    for field in [project, url, model] {
        hash.update((field.len() as u64).to_le_bytes());
        hash.update(field.as_bytes());
    }
    format!("{:x}", hash.finalize())
}

/// The same shape backs the transient disclosure and an explicitly saved
/// result. Never serialize disclosure state or include the payload in Debug.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Access {
    pub id: Uuid,
    pub turn: usize,
    pub slot: usize,
    pub title: String,
    pub tool: String,
    pub shared: Option<String>,
    #[serde(skip)]
    pub open: bool,
}
impl std::fmt::Debug for Access {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Access")
            .field("turn", &self.turn)
            .field("slot", &self.slot)
            .finish_non_exhaustive()
    }
}

pub(crate) use language_model_core::ReasoningEffort as Effort;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) enum Thinking {
    #[default]
    Automatic,
    Enabled(Effort),
    Disabled(Effort),
}

impl Thinking {
    pub fn valid(self) -> bool {
        !matches!(
            self,
            Self::Disabled(Effort::None) | Self::Enabled(Effort::None)
        )
    }

    pub fn toggle(self) -> Self {
        match self {
            Self::Enabled(level) => Self::Disabled(level),
            Self::Disabled(level) => Self::Enabled(level),
            Self::Automatic => Self::Enabled(Effort::Medium),
        }
    }

    pub fn cycle(self) -> Self {
        let levels = Effort::OPENAI_COMPATIBLE_SELECTABLE;
        match self {
            Self::Disabled(_) => self,
            Self::Automatic => Self::Enabled(levels[0]),
            Self::Enabled(current) => {
                let index = levels.iter().position(|&item| item == current);
                Self::Enabled(levels[index.map_or(0, |i| (i + 1) % levels.len())])
            }
        }
    }

    pub fn parameter(self) -> Option<&'static str> {
        match self {
            Self::Automatic => None,
            Self::Disabled(_) => Some(Effort::None.value()),
            Self::Enabled(level) => Some(level.value()),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Record {
    pub id: String,
    pub revision: i64,
    pub title: String,
    pub path: String,
    pub archived: bool,
    pub profile: String,
    pub thinking: Option<Thinking>,
    pub review: String,
    pub saved_tools: Vec<Access>,
    pub turns: Vec<(String, String)>,
}
impl Default for Record {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            revision: 0,
            title: String::new(),
            path: String::new(),
            archived: false,
            profile: String::new(),
            thinking: None,
            review: String::new(),
            saved_tools: vec![],
            turns: vec![],
        }
    }
}
impl Record {
    pub fn push(&mut self, path: &str, prompt: String, answer: String) {
        if self.turns.is_empty() {
            self.title = prompt
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .filter(|c| !c.is_control())
                .take(72)
                .collect();
            if self.title.is_empty() {
                self.title = "Conversation".into();
            }
            self.path = path.to_owned();
        }
        self.turns.push((prompt, answer));
    }
    // The last turn may contain both live and pinned copies of the same call.
    pub fn tools_for_turn<'a>(
        &'a self,
        live: &'a [Access],
        turn: usize,
    ) -> impl Iterator<Item = &'a Access> {
        live.iter()
            .chain(
                self.saved_tools
                    .iter()
                    .filter(move |a| !live.iter().any(|b| b.id == a.id)),
            )
            .filter(move |call| call.turn == turn)
    }

    /// The editor gets source Markdown, independent of the reader's folded
    /// cards, search highlights and rendered links. Never query a file here.
    pub fn markdown(&self, live: &[Access], streaming: Option<(&str, &str)>) -> String {
        use std::fmt::Write as _;
        let mut out = String::new();
        for (i, (q, a)) in self
            .turns
            .iter()
            .map(|(q, a)| (q.as_str(), a.as_str()))
            .chain(streaming)
            .enumerate()
        {
            write!(out, "## User\n\n{q}\n\n").unwrap();
            for call in self.tools_for_turn(live, i) {
                let status = if call.shared.is_some() {
                    "Completed"
                } else {
                    "Rejected"
                };
                let mut label = String::new();
                for ch in call.title.chars() {
                    if ch.is_ascii_punctuation() {
                        label.push('\\');
                    }
                    label.push(if ch.is_control() { ' ' } else { ch });
                }
                write!(out, "**Tool Call: {label}**\nStatus: {status}\n\n").unwrap();
                if let Some(content) = &call.shared {
                    // Results on iOS are raw file/grep output, not ACP Markdown.
                    let longest = content
                        .split(|c| c != '`')
                        .map(str::len)
                        .max()
                        .unwrap_or_default();
                    let fence = "`".repeat(3.max(longest + 1));
                    write!(out, "{fence}text\n{content}").unwrap();
                    if !content.ends_with('\n') {
                        out.push('\n');
                    }
                    writeln!(out, "{fence}\n").unwrap();
                }
            }
            if i < self.turns.len() || !a.is_empty() {
                write!(out, "## Assistant\n\n{a}\n\n").unwrap();
            }
        }
        out
    }

    pub fn export_json(&self) -> Result<String> {
        Ok(serde_json::to_string_pretty(
            &serde_json::json!({"title":self.title,"file":self.path,"turns":self.turns}),
        )?)
    }

    pub fn context(&self) -> Vec<(String, String)> {
        self.turns[self.turns.len().saturating_sub(4)..].to_vec()
    }
    pub fn keep_tool(&mut self, access: &Access) -> Result<()> {
        ensure!(
            !self.archived && self.revision > 0 && access.open && access.shared.is_some(),
            "Résultat indisponible"
        );
        let index = self
            .saved_tools
            .partition_point(|a| (a.turn, a.slot) < (access.turn, access.slot));
        self.saved_tools.insert(index, access.clone());
        if let Err(e) = self.validate_tools() {
            self.saved_tools.remove(index);
            return Err(e);
        }
        Ok(())
    }
    pub fn forget_tool(&mut self, id: Uuid) -> Result<()> {
        let i = self
            .saved_tools
            .iter()
            .position(|a| a.id == id)
            .context("Résultat absent")?;
        self.saved_tools.remove(i);
        Ok(())
    }

    fn validate_tools(&self) -> Result<()> {
        use crate::agent_tools::{MAX_CALLS, MAX_RESULT};
        let mut ids = std::collections::HashSet::new();
        let mut previous = None;
        for a in &self.saved_tools {
            let position = (a.turn, a.slot);
            ensure!(
                a.turn < self.turns.len()
                    && a.slot < MAX_CALLS
                    && previous.is_none_or(|last| last < position)
                    && !a.id.is_nil()
                    && ids.insert(a.id)
                    && matches!(
                        a.tool.as_str(),
                        "read_file" | "list_directory" | "grep" | "find_path"
                    )
                    && a.title.len() <= 8192
                    && a.title.starts_with(&format!("Partagé · {} · ", a.tool))
                    && a.shared
                        .as_ref()
                        .is_some_and(|s| !s.is_empty() && s.len() <= MAX_RESULT),
                "Résultat d’outil invalide"
            );
            previous = Some(position);
        }
        Ok(())
    }

    pub(crate) fn validate(&self) -> Result<()> {
        self.validate_tools()?;
        ensure!(
            Uuid::parse_str(&self.id).is_ok()
                && self.revision >= 0
                && self.review.len() <= 1_048_576
                && self.thinking.is_none_or(Thinking::valid)
                && self.profile.len() <= 64
                && !self.profile.chars().any(char::is_control)
                && !self.title.trim().is_empty()
                && self.title.len() <= 360
                && !self.title.chars().any(char::is_control)
                && !self.path.is_empty()
                && self.path.len() <= 4096
                && (1..=MAX_TURNS).contains(&self.turns.len())
                && self.turns.iter().all(
                    |(p, a)| p.len() <= MAX_PROMPT && a.len() <= crate::agent_review::MAX_BYTES
                ),
            "Conversation invalide ou trop longue"
        );
        Ok(())
    }
}

#[derive(Clone, Default)]
pub struct Filter {
    pub query: String,
    pub archived: bool,
    pub page: usize,
}
pub struct Summary {
    pub id: String,
    pub title: String,
    pub path: String,
    pub count: usize,
    pub updated: i64,
    pub review: bool,
}

// The mention picker must never load saved tool results or pending patches.
pub struct Transcript {
    pub id: String,
    pub scope: String,
    pub revision: i64,
    pub title: String,
    pub turns: Vec<(String, String)>,
}

pub struct Store {
    db: Connection,
    scope: String,
}
impl Store {
    pub fn open(path: &Path, scope: String) -> Result<Self> {
        ensure!(
            scope.len() == 64 && scope.bytes().all(|b| b.is_ascii_hexdigit()),
            "Contexte absent"
        );
        if !path.try_exists()? {
            fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .open(path)?;
        }
        let info = fs::symlink_metadata(path)?;
        ensure!(
            info.is_file() && info.nlink() == 1 && info.mode() & 0o077 == 0,
            "Historique non privé"
        );
        let db = Connection::open_file(path.to_str().context("Chemin de l’historique invalide")?);
        ensure!(db.persistent(), "Historique local indisponible");
        db.exec("PRAGMA secure_delete=ON")?()?;
        db.exec(
            "CREATE TABLE IF NOT EXISTS threads(
            id TEXT PRIMARY KEY, scope TEXT NOT NULL, revision INTEGER NOT NULL,
            title TEXT NOT NULL, path TEXT NOT NULL, archived INTEGER NOT NULL,
            count INTEGER NOT NULL, updated INTEGER NOT NULL, search TEXT NOT NULL,
            turns TEXT NOT NULL)",
        )?()?;
        // Keep the text payload backward compatible with earlier Duo builds.
        if db.select_row::<i64>(
            "SELECT count(*) FROM pragma_table_info('threads') WHERE name='profile'",
        )?()?
            == Some(0)
        {
            db.exec("ALTER TABLE threads ADD COLUMN profile TEXT NOT NULL DEFAULT ''")?()?;
        }
        if db.select_row::<i64>(
            "SELECT count(*) FROM pragma_table_info('threads') WHERE name='review'",
        )?()?
            == Some(0)
        {
            db.exec("ALTER TABLE threads ADD COLUMN review TEXT NOT NULL DEFAULT ''")?()?;
        }
        if db.select_row::<i64>(
            "SELECT count(*) FROM pragma_table_info('threads') WHERE name='thinking'",
        )?()?
            == Some(0)
        {
            db.exec("ALTER TABLE threads ADD COLUMN thinking TEXT NOT NULL DEFAULT 'null'")?()?;
        }
        // Keep tool snapshots out of both the model context and the history search text.
        if db.select_row::<i64>(
            "SELECT count(*) FROM pragma_table_info('threads') WHERE name='saved_tools'",
        )?()?
            == Some(0)
        {
            db.exec("ALTER TABLE threads ADD COLUMN saved_tools TEXT NOT NULL DEFAULT '[]'")?()?;
        }
        db.exec(
            "CREATE INDEX IF NOT EXISTS scoped_threads ON threads(scope,archived,updated DESC,id)",
        )?()?;
        Ok(Self { db, scope })
    }
    pub fn list(&self, filter: &Filter) -> Result<Vec<Summary>> {
        ensure!(
            filter.query.len() <= 256 && filter.page <= 100000,
            "Filtre trop long"
        );
        let rows = self
            .db
            .select_bound::<_, (String, String, String, usize, i64, bool)>(
                "SELECT id,title,path,count,updated,review<>'' FROM threads
            WHERE scope=? AND archived=? AND instr(search,?)>0
            ORDER BY updated DESC,id LIMIT ? OFFSET ?",
            )?((
            self.scope.as_str(),
            filter.archived,
            filter.query.trim().to_lowercase(),
            PAGE + 1,
            PAGE * filter.page,
        ))?;
        Ok(rows
            .into_iter()
            .map(|(id, title, path, count, updated, review)| Summary {
                review,
                id,
                title,
                path,
                count,
                updated,
            })
            .collect())
    }
    pub fn transcript(&self, id: &str) -> Result<Transcript> {
        let (revision,title,data)=self.db.select_row_bound::<_,(i64,String,String)>(
            "SELECT revision,title,turns FROM threads WHERE scope=? AND id=? AND length(CAST(turns AS BLOB))<=262144"
        )?((self.scope.as_str(),id))?.context("Fil introuvable ou trop long pour un résumé (256 Kio)")?;
        let turns: Vec<(String, String)> = serde_json::from_str(&data).context("Fil illisible")?;
        ensure!(
            Uuid::parse_str(id).is_ok()
                && revision > 0
                && !title.trim().is_empty()
                && title.len() <= 360
                && !title.contains(char::is_control)
                && (1..=MAX_TURNS).contains(&turns.len())
                && turns.iter().all(
                    |(p, a)| p.len() <= MAX_PROMPT && a.len() <= crate::agent_review::MAX_BYTES
                ),
            "Échanges invalides"
        );
        Ok(Transcript {
            id: id.into(),
            scope: self.scope.clone(),
            revision,
            title,
            turns,
        })
    }

    pub fn check_revision(&self, id: &str, revision: i64) -> Result<()> {
        let current =
            self.db.select_row_bound::<_, i64>(
                "SELECT revision FROM threads WHERE scope=? AND id=?",
            )?((self.scope.as_str(), id))?;
        ensure!(
            current == Some(revision),
            "Fil modifié ou supprimé · retirez son résumé et recommencez"
        );
        Ok(())
    }

    pub fn get(&self, id: &str) -> Result<Record> {
        let (revision,title,path,archived,data,profile,review,saved,thinking)=self.db.select_row_bound::<_,(i64,String,String,bool,String,String,String,String,String)>(
            "SELECT revision,title,path,archived,turns,profile,review,saved_tools,thinking FROM threads WHERE scope=? AND id=? AND length(CAST(thinking AS BLOB))<=128 AND length(CAST(turns AS BLOB))<=24000000 AND length(CAST(review AS BLOB))<=1048576 AND length(CAST(saved_tools AS BLOB))<=33554432")?(
            (self.scope.as_str(),id))?.context("Conversation introuvable")?;
        let record = Record {
            id: id.into(),
            revision,
            title,
            path,
            archived,
            profile,
            thinking: serde_json::from_str(&thinking)
                .context("Réglage de raisonnement illisible")?,
            review,
            saved_tools: serde_json::from_str(&saved)
                .context("Résultats enregistrés illisibles")?,
            turns: serde_json::from_str(&data).context("Historique illisible")?,
        };
        record.validate()?;
        Ok(record)
    }
    fn changed(&self) -> Result<()> {
        ensure!(
            self.db.select_row::<i64>("SELECT changes()")?()? == Some(1),
            "La conversation a changé. Actualisez l’historique."
        );
        Ok(())
    }
    pub fn save(&self, item: &Record) -> Result<()> {
        item.validate()?;
        let data = serde_json::to_string(&item.turns)?;
        let saved = serde_json::to_string(&item.saved_tools)?;
        let thinking = serde_json::to_string(&item.thinking)?;
        ensure!(saved.len() <= 33554432, "Résultats trop volumineux");
        let mut search = format!("{}\n{}", item.title, item.path);
        for (prompt, answer) in &item.turns {
            search.push('\n');
            search.push_str(prompt);
            search.push('\n');
            search.push_str(answer);
        }
        let timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_millis() as i64;
        let values = (
            item.title.as_str(),
            item.path.as_str(),
            item.archived,
            item.turns.len(),
            timestamp,
            search.to_lowercase(),
            data.as_str(),
            (
                item.profile.as_str(),
                item.review.as_str(),
                saved.as_str(),
                thinking.as_str(),
            ),
            self.scope.as_str(),
            item.id.as_str(),
        );
        if item.revision == 0 {
            self.db.exec_bound("INSERT INTO threads(title,path,archived,count,updated,search,turns,profile,review,saved_tools,thinking,scope,id,revision)
                VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,1)")?(values)?;
        } else {
            self.db.exec_bound("UPDATE threads SET title=?,path=?,archived=?,count=?,updated=?,search=?,turns=?,profile=?,review=?,saved_tools=?,thinking=?,revision=revision+1
                WHERE scope=? AND id=? AND revision=?")?((values,item.revision))?;
        }
        self.changed()
    }
    pub fn remove(&self, record: &Record) -> Result<()> {
        self.db
            .exec_bound("DELETE FROM threads WHERE scope=? AND id=? AND revision=?")?((
            self.scope.as_str(),
            record.id.as_str(),
            record.revision,
        ))?;
        self.changed()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn migrate_profile_without_losing_previous_turns() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("old.sqlite");
        let key = scope("local:repo", "url", "model");
        let id = Uuid::new_v4().to_string();
        {
            fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .open(&path)?;
            let db = Connection::open_file(path.to_str().unwrap());
            db.exec("CREATE TABLE threads(id TEXT PRIMARY KEY, scope TEXT NOT NULL, revision INTEGER NOT NULL,title TEXT NOT NULL,path TEXT NOT NULL,archived INTEGER NOT NULL,count INTEGER NOT NULL,updated INTEGER NOT NULL,search TEXT NOT NULL,turns TEXT NOT NULL)")?()?;
            db.exec_bound("INSERT INTO threads VALUES(?,?,1,'Titre','x.py',0,1,1,'titre',?)")?((
                id.as_str(),
                key.as_str(),
                r#"[["Question","Réponse"]]"#,
            ))?;
        }
        let store = Store::open(&path, key.clone())?;
        let mut r = store.get(&id)?;
        assert_eq!(r.profile, "");
        assert_eq!(r.thinking, None);
        r.thinking = Some(Thinking::Disabled(Effort::High));
        r.profile = "ask".into();
        store.save(&r)?;
        drop(store);
        let saved = Store::open(&path, key)?.get(&id)?;
        assert_eq!(saved.profile, "ask");
        assert_eq!(saved.thinking, r.thinking);
        assert_eq!(saved.turns, r.turns);
        assert_eq!(saved.revision, 2);
        Ok(())
    }
    #[test]
    fn thinking_uses_desktop_efforts_and_restores_the_last_choice() {
        let mut mode = Thinking::default();
        assert_eq!(mode.parameter(), None);
        assert_eq!(mode.toggle().parameter(), Some("medium"));
        for level in [
            "minimal", "low", "medium", "high", "xhigh", "max", "minimal",
        ] {
            mode = mode.cycle();
            assert_eq!(mode.parameter(), Some(level));
            assert_eq!(mode.toggle().parameter(), Some("none"));
            assert_eq!(mode.toggle().cycle().toggle(), mode);
        }
        assert!(!Thinking::Enabled(Effort::None).valid());
    }

    #[test]
    fn multiline_prompt_uses_utf8_bytes_and_survives_reload() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("chat.sqlite");
        let key = scope("local:repo", "url", "model");
        let mut r = Record::default();
        for empty in ["", " \n\t", "\r\n"] {
            assert!(validate_prompt(empty).is_err());
        }
        let text = format!("  é\n{}", "x".repeat(MAX_PROMPT - 5));
        assert_eq!(text.len(), MAX_PROMPT);
        validate_prompt(&text)?;
        assert!(validate_prompt(&(text.clone() + "!")).is_err());
        r.push("lib.rs", text.clone(), "OK".into());
        Store::open(&path, key.clone())?.save(&r)?;
        let db = Store::open(&path, key)?;
        assert_eq!(db.get(&r.id)?.turns[0].0, text);
        r.turns[0].0.push('!');
        assert!(r.validate().is_err());
        Ok(())
    }

    #[test]
    fn restart_scope_history_and_context() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("chat.sqlite");
        let key = scope("local:repo", "url", "model");
        let mut r = Record::default();
        for n in 0..7 {
            r.push(
                "src/lib.rs",
                format!("Éditeur {n}"),
                format!("réponse {n} 🦀"),
            );
        }
        Store::open(&path, key.clone())?.save(&r)?;
        let db = Store::open(&path, key)?;
        let saved = db.get(&r.id)?;
        assert_eq!(saved.turns, r.turns);
        assert_eq!(saved.context(), r.turns[3..]);
        assert_eq!(saved.title, "Éditeur 0");
        for k in [
            scope("ssh:repo", "url", "model"),
            scope("local:repo", "url2", "model"),
            scope("local:repo", "url", "model2"),
        ] {
            let other = Store::open(&path, k)?;
            assert!(other.list(&Filter::default())?.is_empty());
            assert!(other.get(&r.id).is_err());
            assert!(other.remove(&saved).is_err());
            assert!(other.save(&saved).is_err());
        }
        assert_eq!(db.get(&r.id)?.turns.len(), 7);
        Ok(())
    }
    #[test]
    fn mentions_check_scope_updates_and_removal() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("chat.sqlite");
        let db = Store::open(&path, scope("project", "url", "model"))?;
        let mut record = Record::default();
        for n in 0..6 {
            record.push(
                "example.py",
                format!("Demande {n}"),
                format!("Réponse {n} 🦀"),
            );
        }
        record.review = "private patch".into();
        db.save(&record)?;
        let text = db.transcript(&record.id)?;
        assert_eq!(text.turns, record.turns);
        db.check_revision(&text.id, text.revision)?;
        for other in [
            scope("other", "url", "model"),
            scope("project", "other", "model"),
            scope("project", "url", "other"),
        ] {
            let other = Store::open(&path, other)?;
            assert!(other.transcript(&text.id).is_err());
            assert!(other.check_revision(&text.id, text.revision).is_err());
        }
        let mut changed = db.get(&text.id)?;
        changed.archived = true;
        db.save(&changed)?;
        assert!(db.check_revision(&text.id, text.revision).is_err());
        let next = db.transcript(&text.id)?;
        db.remove(&db.get(&next.id)?)?;
        assert!(db.check_revision(&next.id, next.revision).is_err());
        assert!(db.transcript(&next.id).is_err());
        Ok(())
    }

    #[test]
    fn saved_tools_scoped_ordered_and_separate_from_context() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("chat.sqlite");
        let s = scope("ssh:repo", "endpoint", "model");
        let db = Store::open(&path, s.clone())?;
        let mut r = Record::default();
        r.push("a", "Question".into(), "Réponse".into());
        db.save(&r)?;
        let mut r = db.get(&r.id)?;
        let original = r.clone();
        let card = |slot| Access {
            id: Uuid::new_v4(),
            turn: 0,
            slot,
            title: "Partagé · read_file · Onglet ouvert\nLire test.py".into(),
            tool: "read_file".into(),
            shared: Some(format!("contenu isolé {slot}")),
            open: true,
        };
        let first = card(0);
        let second = card(2);
        r.keep_tool(&second)?;
        r.keep_tool(&first)?;
        assert!(r.keep_tool(&card(0)).is_err());
        assert!(
            r.keep_tool(&Access {
                id: first.id,
                ..card(1)
            })
            .is_err()
        );
        assert!(
            r.keep_tool(&Access {
                shared: None,
                ..card(1)
            })
            .is_err()
        );
        assert!(r.keep_tool(&Access { turn: 1, ..card(1) }).is_err());
        assert!(r.keep_tool(&card(4)).is_err());
        assert!(
            r.keep_tool(&Access {
                title: "Refusé · read_file".into(),
                ..card(1)
            })
            .is_err()
        );
        assert!(
            r.keep_tool(&Access {
                open: false,
                ..card(1)
            })
            .is_err()
        );
        assert!(
            r.keep_tool(&Access {
                shared: Some("x".repeat(8193)),
                ..card(1)
            })
            .is_err()
        );
        db.save(&r)?;
        assert!(db.save(&original).is_err());
        drop(db);
        let other = Store::open(&path, scope("ssh:repo", "other", "model"))?;
        assert!(other.get(&r.id).is_err());
        let db = Store::open(&path, s)?;
        let mut saved = db.get(&r.id)?;
        assert_eq!(saved.saved_tools.len(), 2);
        assert!(saved.saved_tools.iter().all(|a| !a.open));
        assert_eq!(saved.saved_tools[0].id, first.id);
        assert_eq!(saved.saved_tools[1].shared, second.shared);
        assert_eq!(saved.context(), original.context());
        assert!(!format!("{saved:?}").contains("isolé"));
        assert_eq!(saved.export_json()?, original.export_json()?);
        assert!(
            db.list(&Filter {
                query: "isolé".into(),
                ..Default::default()
            })?
            .is_empty()
        );
        assert!(other.save(&saved).is_err());
        saved.push("a", "Suite".into(), "Fin".into());
        saved.archived = true;
        saved.title = "Archive".into();
        db.save(&saved)?;
        let mut archive = db.get(&r.id)?;
        assert!(!archive.saved_tools.is_empty() && archive.keep_tool(&card(1)).is_err());
        archive.forget_tool(first.id)?;
        assert!(archive.forget_tool(first.id).is_err());
        db.save(&archive)?;
        let restored = db.get(&r.id)?;
        assert!(restored.archived && restored.turns.len() == 2);
        assert_eq!(restored.saved_tools.len(), 1);
        assert_eq!(restored.saved_tools[0].id, second.id);
        db.remove(&restored)?;
        assert!(db.get(&r.id).is_err());
        Ok(())
    }

    #[test]
    fn rename_archive_search_delete_without_resurrection() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = Store::open(&dir.path().join("chat.sqlite"), scope("a", "b", "c"))?;
        let mut r = Record::default();
        r.push("a", "Premier".into(), "Réponse 🦀 100%".into());
        db.save(&r)?;
        let stale = db.get(&r.id)?;
        let mut updated = stale.clone();
        updated.title = "Renommé".into();
        updated.archived = true;
        db.save(&updated)?;
        assert!(db.save(&stale).is_err() && db.remove(&stale).is_err());
        assert!(db.list(&Filter::default())?.is_empty());
        for q in ["RENOMMÉ", "RÉPONSE 🦀 100%"] {
            let rows = db.list(&Filter {
                query: q.into(),
                archived: true,
                page: 0,
            })?;
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].id, r.id);
            assert_eq!(rows[0].title, updated.title);
            assert_eq!(rows[0].count, 1);
            assert_eq!(rows[0].path, "a");
            assert!(rows[0].updated > 0);
        }
        let mut restored = db.get(&r.id)?;
        restored.archived = false;
        db.save(&restored)?;
        let fresh = db.get(&r.id)?;
        assert!(!fresh.archived);
        db.remove(&fresh)?;
        assert!(db.get(&r.id).is_err() && db.save(&fresh).is_err());
        Ok(())
    }
    #[test]
    fn page_and_reject_nonprivate_storage() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("chat.sqlite");
        let key = scope("x", "y", "z");
        let db = Store::open(&path, key.clone())?;
        for i in 0..PAGE + 2 {
            let mut r = Record::default();
            r.push("a", format!("Fil {i}"), "ok".into());
            db.save(&r)?;
        }
        let page = db.list(&Filter::default())?;
        let rest = db.list(&Filter {
            page: 1,
            ..Default::default()
        })?;
        assert_eq!(page.len(), PAGE + 1);
        assert_eq!(rest.len(), 2);
        assert_eq!(page[PAGE].id, rest[0].id);
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&path, &link)?;
        assert!(Store::open(&link, key.clone()).is_err());
        fs::hard_link(&path, &link.with_extension("hard"))?;
        assert!(Store::open(&path, key).is_err());
        Ok(())
    }
}

#[test]
fn thread_markdown_keeps_sources_and_separates_tool_outputs() {
    let mut r = Record::default();
    r.push(
        "secret/file.rs",
        "Écris **ici**".into(),
        "[lien](https://example.org)".into(),
    );
    let plain = "## User\n\nÉcris **ici**\n\n## Assistant\n\n[lien](https://example.org)\n\n";
    assert_eq!(r.markdown(&[], None), plain);
    let access = Access {
        id: Uuid::new_v4(),
        turn: 0,
        slot: 0,
        title: "a*b".into(),
        tool: "read_file".into(),
        shared: Some("x\n```\n## code".into()),
        open: false,
    };
    r.saved_tools.push(access.clone());
    let rejected = Access {
        id: Uuid::new_v4(),
        slot: 1,
        title: "refus".into(),
        shared: None,
        ..access.clone()
    };
    let md = r.markdown(&[access, rejected], Some(("ensuite", "rép")));
    assert_eq!(md.matches("## User").count(), 2);
    assert_eq!(md.matches("## code").count(), 1);
    assert!(md.contains("**Tool Call: a\\*b**\nStatus: Completed\n\n````text\nx\n```\n## code\n````\n\n**Tool Call: refus**\nStatus: Rejected\n\n## Assistant"));
    assert!(md.ends_with("## User\n\nensuite\n\n## Assistant\n\nrép\n\n"));
    assert!(!md.contains("secret/file.rs"));
    assert!(r.markdown(&[], None).contains("## code"));
    assert!(!r.export_json().unwrap().contains("## code"));
}
