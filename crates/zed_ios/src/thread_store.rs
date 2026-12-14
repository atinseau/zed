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
pub fn scope(project: &str, url: &str, model: &str) -> String {
    let mut hash = Sha256::new();
    for field in [project, url, model] {
        hash.update((field.len() as u64).to_le_bytes());
        hash.update(field.as_bytes());
    }
    format!("{:x}", hash.finalize())
}

#[derive(Clone, Debug)]
pub struct Record {
    pub id: String,
    pub revision: i64,
    pub title: String,
    pub path: String,
    pub archived: bool,
    pub profile: String,
    pub review: String,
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
            review: String::new(),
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
    pub fn context(&self) -> Vec<(String, String)> {
        self.turns[self.turns.len().saturating_sub(4)..].to_vec()
    }
    fn validate(&self) -> Result<()> {
        ensure!(
            Uuid::parse_str(&self.id).is_ok()
                && self.revision >= 0
                && self.review.len() <= 1_048_576
                && self.profile.len() <= 64
                && !self.profile.chars().any(char::is_control)
                && !self.title.trim().is_empty()
                && self.title.len() <= 360
                && !self.title.chars().any(char::is_control)
                && !self.path.is_empty()
                && self.path.len() <= 4096
                && (1..=MAX_TURNS).contains(&self.turns.len())
                && self
                    .turns
                    .iter()
                    .all(|(p, a)| p.len() <= 4096 && a.len() <= crate::agent_review::MAX_BYTES),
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
    pub fn get(&self, id: &str) -> Result<Record> {
        let (revision,title,path,archived,data,profile,review)=self.db.select_row_bound::<_,(i64,String,String,bool,String,String,String)>(
            "SELECT revision,title,path,archived,turns,profile,review FROM threads WHERE scope=? AND id=? AND length(CAST(turns AS BLOB))<=24000000 AND length(CAST(review AS BLOB))<=1048576")?(
            (self.scope.as_str(),id))?.context("Conversation introuvable")?;
        let record = Record {
            id: id.into(),
            revision,
            title,
            path,
            archived,
            profile,
            review,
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
            (item.profile.as_str(), item.review.as_str()),
            self.scope.as_str(),
            item.id.as_str(),
        );
        if item.revision == 0 {
            self.db.exec_bound("INSERT INTO threads(title,path,archived,count,updated,search,turns,profile,review,scope,id,revision)
                VALUES(?,?,?,?,?,?,?,?,?,?,?,1)")?(values)?;
        } else {
            self.db.exec_bound("UPDATE threads SET title=?,path=?,archived=?,count=?,updated=?,search=?,turns=?,profile=?,review=?,revision=revision+1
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
        r.profile = "ask".into();
        store.save(&r)?;
        drop(store);
        let saved = Store::open(&path, key)?.get(&id)?;
        assert_eq!(saved.profile, "ask");
        assert_eq!(saved.turns, r.turns);
        assert_eq!(saved.revision, 2);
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
