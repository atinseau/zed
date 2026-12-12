use crate::ssh;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub const MAX: u64 = 2 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Remote {
    pub label: String,
    pub user: String,
    pub host: String,
    pub port: u16,
    pub root: String,
}

impl Remote {
    pub fn parse(address: &str) -> Result<Self> {
        let uri = url::Url::parse(&format!(
            "ssh://{}",
            address.trim().trim_start_matches("ssh://")
        ))?;
        ensure!(
            uri.password().is_none() && uri.query().is_none() && uri.fragment().is_none(),
            "Adresse SSH sans mot de passe requise"
        );
        let host = uri
            .host_str()
            .context("Hôte manquant")?
            .trim_matches(['[', ']'])
            .to_owned();
        ensure!(
            !uri.username().is_empty() && !host.is_empty(),
            "Format attendu : nom@serveur:22/dossier"
        );
        let root = if uri.path().is_empty() {
            "."
        } else {
            uri.path()
        };
        ensure!(
            !root.contains('%') && !uri.username().contains('%'),
            "Adresse encodée non prise en charge"
        );
        Ok(Self {
            label: host.clone(),
            user: uri.username().to_owned(),
            host,
            port: uri.port().unwrap_or(22),
            root: root.to_owned(),
        })
    }
    pub fn endpoint(&self) -> String {
        format!("[{}]:{}", self.host, self.port)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Project {
    Local(String),
    Server(Remote),
}
impl Project {
    pub fn name(&self) -> &str {
        match self {
            Self::Local(n) => n,
            Self::Server(r) => &r.label,
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub servers: Vec<Remote>,
    pub pins: std::collections::BTreeMap<String, String>,
    pub recent: Option<(String, String)>,
    pub open_tabs: Vec<String>,
    pub editor_theme: Option<String>,
}

pub fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").expect("iOS application container"))
}
pub fn data() -> PathBuf {
    home().join("Library/Application Support/Zed")
}
pub fn projects() -> PathBuf {
    home().join("Documents")
}

pub fn valid(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && name.len() <= 200
        && !name.contains(['/', '\\'])
        && !name.chars().any(char::is_control)
}
pub fn validate(path: &str) -> Result<()> {
    ensure!(
        path.is_empty() || path.split('/').all(valid),
        "Chemin non valide"
    );
    Ok(())
}
pub fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_owned()
    } else {
        format!("{dir}/{name}")
    }
}
pub fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |p| p.0)
}
pub fn leaf(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or("")
}

pub fn atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().context("Dossier absent")?;
    let tmp = dir.join(format!(".zed-{}", Uuid::new_v4()));
    let mut file = fs::File::create_new(&tmp)?;
    let result = (|| -> Result<()> {
        file.write_all(bytes)?;
        file.sync_all()?;
        if path.exists() {
            fs::set_permissions(&tmp, fs::metadata(path)?.permissions())?;
        }
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if result.is_err()
        && let Err(e) = fs::remove_file(tmp)
    {
        eprintln!("Temporary file: {e}");
    }
    result
}
impl Settings {
    pub fn load() -> Result<Self> {
        fs::create_dir_all(data())?;
        fs::create_dir_all(projects())?;
        let path = data().join("settings.json");
        if !path.exists() {
            return Ok(Self::default());
        }
        Ok(serde_json::from_slice(&fs::read(path)?)?)
    }
    pub fn save(&self) -> Result<()> {
        atomic(
            &data().join("settings.json"),
            &serde_json::to_vec_pretty(self)?,
        )
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub folder: bool,
}
pub fn sorted(mut entries: Vec<Entry>) -> Vec<Entry> {
    entries.sort_by_cached_key(|e| (!e.folder, e.name.to_lowercase()));
    entries
}
pub fn list(dir: &Path) -> Result<Vec<Entry>> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if valid(&name)
            && (kind.is_dir() || kind.is_file())
            && !name.starts_with(".zed-")
            && name != ".DS_Store"
        {
            entries.push(Entry {
                name,
                folder: kind.is_dir(),
            });
        }
    }
    Ok(sorted(entries))
}
pub fn local_projects() -> Result<Vec<String>> {
    Ok(list(&projects())?
        .into_iter()
        .filter(|e| e.folder && !e.name.starts_with('.'))
        .map(|e| e.name)
        .collect())
}
pub fn new_project(name: &str) -> Result<()> {
    ensure!(
        valid(name) && !name.starts_with('.'),
        "Nom de projet non valide"
    );
    fs::create_dir(projects().join(name)).context("Projet existant ou dossier inaccessible")
}
pub fn resolve(root: &Path, rel: &str) -> Result<PathBuf> {
    validate(rel)?;
    let mut path = root.to_path_buf();
    ensure!(!path.is_symlink(), "Lien symbolique refusé");
    for name in rel.split('/').filter(|s| !s.is_empty()) {
        path.push(name);
        ensure!(!path.is_symlink(), "Lien symbolique refusé");
    }
    Ok(path)
}
pub fn decode(bytes: Vec<u8>) -> Result<String> {
    ensure!(bytes.len() as u64 <= MAX, "Limite de 2 Mio");
    ensure!(!bytes.contains(&0), "Fichier binaire");
    String::from_utf8(bytes).context("Fichier non UTF-8")
}
pub fn read(path: &Path) -> Result<String> {
    ensure!(path.is_file(), "Fichier introuvable");
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(MAX + 1)
        .read_to_end(&mut bytes)?;
    decode(bytes)
}

#[derive(Clone)]
pub enum Operation {
    List,
    Read,
    NewFile,
    NewFolder,
    Copy(String),
    Save { base: String, text: String },
}
pub enum Reply {
    Entries(Vec<Entry>),
    Document(String),
    Created,
    Saved,
    Trust(String),
}

pub fn perform(project: &Project, rel: &str, op: &Operation, pin: Option<String>) -> Result<Reply> {
    validate(rel)?;
    if let Operation::Save { text, .. } | Operation::Copy(text) = op {
        ensure!(text.len() as u64 <= MAX, "Limite de 2 Mio");
    }
    match project {
        Project::Server(server) => ssh::perform(server, rel, op, pin),
        Project::Local(name) => {
            ensure!(valid(name), "Projet non valide");
            let path = resolve(&projects().join(name), rel)?;
            match op {
                Operation::List => Ok(Reply::Entries(list(&path)?)),
                Operation::Read => Ok(Reply::Document(read(&path)?)),
                Operation::NewFile => {
                    fs::File::create_new(path)?;
                    Ok(Reply::Created)
                }
                Operation::Copy(text) => {
                    fs::File::create_new(path)?.write_all(text.as_bytes())?;
                    Ok(Reply::Created)
                }
                Operation::NewFolder => {
                    fs::create_dir(path)?;
                    Ok(Reply::Created)
                }
                Operation::Save { base, text } => {
                    ensure!(
                        &read(&path)? == base,
                        "Conflit de versions. Enregistrez une copie."
                    );
                    atomic(&path, text.as_bytes())?;
                    Ok(Reply::Saved)
                }
            }
        }
    }
}

#[derive(Deserialize)]
pub struct Pairing {
    pub server: Remote,
    pub pin: String,
    pub expires: u64,
}
pub fn paired() -> Option<Pairing> {
    let pair: Pairing = serde_json::from_slice(&fs::read(data().join("mac.json")).ok()?).ok()?;
    (pair.server.host == "127.0.0.1"
        && pair.expires
            > std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .ok()?
                .as_secs())
    .then_some(pair)
}
pub fn pin(remote: &Remote, settings: &Settings) -> Option<String> {
    if let Some(pair) = paired()
        && pair.server == *remote
    {
        return Some(pair.pin);
    }
    settings.pins.get(&remote.endpoint()).cloned()
}
pub fn imported() -> Vec<Remote> {
    fs::read(data().join("imported.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}
