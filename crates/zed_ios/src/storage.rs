#[path = "storage_coordinator.rs"]
mod coordinator;
#[path = "entry_copy.rs"]
pub(super) mod entry_copy;
#[path = "storage_local.rs"]
mod local;
use crate::{source_control, ssh};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU16, Ordering},
    },
};
use uuid::Uuid;

pub const MAX_ENTRIES: usize = 512;

#[derive(Default)]
pub(super) struct Listing {
    count: usize,
    dots: usize,
    finder_metadata: usize,
    entries: Vec<Entry>,
}

impl Listing {
    pub(super) fn push(&mut self, name: Option<&str>, folder: bool, regular: bool) -> Result<()> {
        if matches!(name, Some("." | "..")) && self.dots < 2 {
            self.dots += 1;
            return Ok(());
        }
        // Count even unsupported entries so hidden files cannot defeat the limit.
        self.count += 1;
        ensure!(
            self.count <= MAX_ENTRIES,
            "Dossier trop volumineux (limite de {MAX_ENTRIES} entrées)"
        );
        if name.is_some_and(|s| s.eq_ignore_ascii_case(".DS_Store")) && regular {
            self.finder_metadata += 1;
        }
        if let Some(name) = name
            && (folder || regular)
            && valid(name)
        {
            self.entries.push(Entry {
                name: name.to_owned(),
                folder,
            });
        }
        Ok(())
    }

    pub(super) fn require_space(&self) -> Result<()> {
        ensure!(
            self.count < MAX_ENTRIES,
            "Limite de {MAX_ENTRIES} entrées atteinte dans ce dossier"
        );
        Ok(())
    }

    pub(super) fn finish(self) -> Vec<Entry> {
        sorted(self.entries)
    }
}

pub const MAX: u64 = 2 * 1024 * 1024;

#[derive(Debug)]
struct PairedProject {
    id: String,
    port: AtomicU16,
}

// The Mac can renew its listener without changing the paired directory.
impl PartialEq for PairedProject {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}
impl Eq for PairedProject {}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Remote {
    pub label: String,
    pub user: String,
    pub host: String,
    pub port: u16,
    pub root: String,
    #[serde(skip)]
    paired_project: Option<Arc<PairedProject>>,
    #[serde(skip)]
    pub(super) canonical_root: Arc<OnceLock<String>>,
}

impl Remote {
    pub fn parse(address: &str) -> Result<Self> {
        const ENCODED_ADDRESS: &str = "Adresse encodée non prise en charge";
        // URL parsing discards controls and collapses dot segments before
        // SFTP can resolve an alias. Compare the path with the original input.
        ensure!(!address.contains('%'), ENCODED_ADDRESS);
        ensure!(
            !address
                .chars()
                .any(|ch| ch.is_control() || ch.is_whitespace()),
            "Adresse SSH sans espaces ni caractères de contrôle requise"
        );
        let address = address.strip_prefix("ssh://").unwrap_or(address);
        let (authority, path) = address.split_at(address.find('/').unwrap_or(address.len()));
        let uri = url::Url::parse(&format!("ssh://{address}"))?;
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
            !uri.username().is_empty()
                && !host.is_empty()
                && !authority.ends_with(':')
                && authority
                    .split_once('@')
                    .is_some_and(|(user, _)| user == uri.username()),
            "Format attendu : nom@serveur:22/dossier"
        );
        ensure!(!uri.as_str().contains('%'), ENCODED_ADDRESS);
        ensure!(
            uri.path() == path && !path.contains("//") && !path.contains('\\'),
            "Chemin SSH non valide. Utilisez un chemin absolu sans . ni .."
        );
        let port = uri.port().unwrap_or(22);
        ensure!(port != 0, "Le port SSH doit être compris entre 1 et 65535");
        let root = if path.is_empty() { "." } else { path };
        Ok(Self {
            label: host.clone(),
            user: uri.username().to_owned(),
            host,
            port,
            root: root.to_owned(),
            paired_project: None,
            canonical_root: Default::default(),
        })
    }
    pub(super) fn is_paired(&self) -> bool {
        self.paired_project.is_some()
    }

    // The SSH panel identifies a profile before its session root is resolved.
    // Project switches still compare the full Remote, including canonical_root.
    pub fn same_profile(&self, other: &Self) -> bool {
        self.paired_project == other.paired_project
            && self.user == other.user
            && self.root == other.root
            && self.endpoint() == other.endpoint()
    }

    // The host key and configured alias bind a manual profile. The paired
    // helper deliberately rotates its key and port for the same project.
    pub(crate) fn session_id(&self, settings: &Settings) -> Option<String> {
        let id = if let Some(pair) = &self.paired_project {
            serde_json::to_string(&("paired", &pair.id)).ok()?
        } else {
            let key = pin(self, settings).filter(|s| !s.is_empty())?;
            serde_json::to_string(&("ssh", &self.user, self.endpoint(), &self.root, key)).ok()?
        };
        Some(crate::thread_store::scope("ssh-layout-v1", &id, ""))
    }
    pub(crate) fn root_id(&self) -> Option<String> {
        Some(crate::thread_store::scope(
            "ssh-root-v1",
            self.canonical_root.get()?,
            "",
        ))
    }

    pub fn endpoint(&self) -> String {
        let port = self
            .paired_project
            .as_ref()
            .map_or(self.port, |project| project.port.load(Ordering::Relaxed));
        endpoint(&self.host, port)
    }
}

fn endpoint(host: &str, port: u16) -> String {
    let host = host.trim_matches(['[', ']']);
    let host = match host.parse::<std::net::IpAddr>() {
        Ok(address) => address.to_canonical().to_string(),
        Err(_) => host.to_ascii_lowercase(),
    };
    format!("[{host}]:{port}")
}

pub(crate) type DirectoryIdentity = (u64, u64);

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(transparent)]
pub struct LocalProject {
    pub name: String,
    #[serde(skip)]
    identity: Arc<OnceLock<DirectoryIdentity>>,
}

impl LocalProject {
    pub(crate) fn identity(&self) -> Option<DirectoryIdentity> {
        self.identity.get().copied()
    }

    fn new(name: String) -> Self {
        Self {
            name,
            identity: Default::default(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Project {
    Local(LocalProject),
    Server(Remote),
}
impl Project {
    pub fn local(name: String) -> Self {
        Self::Local(LocalProject::new(name))
    }

    pub(crate) fn resume_local(name: String, identity: Option<DirectoryIdentity>) -> Self {
        let local = LocalProject::new(name);
        if let Some(identity) = identity {
            let _ = local.identity.set(identity);
        }
        Self::Local(local)
    }

    // Only an explicit project open may select a new target for an alias.
    // Operation snapshots must share the root selected by the initial list.
    pub fn for_open(mut self) -> Self {
        match &mut self {
            Self::Local(project) => {
                project.identity = Default::default();
            }
            Self::Server(remote) => {
                remote.canonical_root = Default::default();
                // Request snapshots share renewals, but the profile row is
                // a snapshot of the pairing file at the last refresh.
                if let Some(project) = &remote.paired_project {
                    remote.paired_project = Some(Arc::new(PairedProject {
                        id: project.id.clone(),
                        port: AtomicU16::new(remote.port),
                    }));
                }
            }
        }
        self
    }

    // Never use a display label alone as the history namespace. Local opens pin
    // the directory identity. A paired Mac may renew its listener and host key.
    fn project_identity(&self, settings: &Settings) -> Result<String> {
        let identity = match self {
            Self::Local(p) => serde_json::to_string(&(
                "local",
                &p.name,
                p.identity.get().context("Projet local non vérifié")?,
            ))?,
            Self::Server(r) => {
                if let Some(pair) = &r.paired_project {
                    serde_json::to_string(&("paired", &pair.id))?
                } else {
                    let pin = pin(r, settings)
                        .filter(|p| !p.is_empty())
                        .context("Clé du serveur indisponible")?;
                    let root = r.canonical_root.get().context("Dossier SSH non vérifié")?;
                    serde_json::to_string(&("ssh", &r.user, r.endpoint(), root, pin))?
                }
            }
        };
        Ok(identity)
    }

    pub fn bookmark_scope(&self, settings: &Settings) -> Result<String> {
        Ok(crate::thread_store::scope(&self.project_identity(settings)?, "bookmarks", "v1"))
    }

    pub fn agent_scope(&self, settings: &Settings) -> Result<String> {
        Ok(crate::thread_store::scope(
            &self.project_identity(settings)?,
            settings.endpoint(),
            settings.model(),
        ))
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Local(project) => &project.name,
            Self::Server(server) => &server.label,
        }
    }
}

#[derive(Clone,Copy,Debug,Default,PartialEq,Serialize,Deserialize)]
#[serde(rename_all="snake_case")]
pub enum GitDiffBase {
    #[default]
    Head,
    DefaultBranch,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub servers: Vec<Remote>,
    pub pins: std::collections::BTreeMap<String, String>,
    pub recent: Option<(String, String)>,
    pub open_tabs: Vec<String>,
    #[serde(
        default,
        deserialize_with = "crate::ios::tab_session::read_layout",
        skip_serializing_if = "Option::is_none"
    )]
    pub layout: Option<crate::ios::tab_session::Layout>,
    #[serde(
        default,
        deserialize_with = "crate::ios::remote_session::read_sessions",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub ssh_sessions: Vec<crate::ios::remote_session::Saved>,
    #[serde(
        default,
        deserialize_with = "crate::ios::recents::read",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub recent_projects: Vec<crate::ios::recents::Record>,
    pub recents_initialized: bool,
    #[serde(
        default,
        skip_serializing_if = "std::collections::BTreeMap::is_empty",
        deserialize_with = "crate::ios::toolchains::read_settings"
    )]
    pub python_toolchains: std::collections::BTreeMap<String, crate::ios::toolchains::Preferences>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub bookmarks: crate::ios::bookmarks::Catalog,
    pub editor_theme: Option<String>,
    pub git_diff_base: GitDiffBase,
    pub git_panel: crate::git_listing::Preferences,
    pub agent_endpoint: Option<String>,
    pub agent_model: Option<String>,
    pub agent_buffered: bool,
    #[serde(
        default,
        skip_serializing_if = "std::collections::BTreeMap::is_empty",
        deserialize_with = "crate::ios::agent_profiles::read_settings"
    )]
    pub agent_profiles: std::collections::BTreeMap<String, crate::ios::agent_profiles::Catalog>,
    pub disable_open_on_paste: bool,
    pub editing_mode: crate::ios::modal::EditingMode,
}

fn container_path(value: Option<std::ffi::OsString>) -> Result<PathBuf> {
    let path = PathBuf::from(value.context("Conteneur iOS introuvable")?);
    ensure!(
        path.is_absolute() && path.parent().is_some(),
        "Conteneur iOS non valide"
    );
    Ok(path)
}

fn home() -> Result<PathBuf> {
    container_path(std::env::var_os("HOME"))
}

fn container_directory(relative: &str) -> PathBuf {
    // Older path-only callers still run after a startup error. A child of
    // a non-directory fails closed instead of resolving against the cwd.
    home()
        .unwrap_or_else(|_| PathBuf::from("/dev/null"))
        .join(relative)
}

pub fn data() -> PathBuf {
    container_directory("Library/Application Support/Zed")
}
pub fn projects() -> PathBuf {
    container_directory("Documents")
}

fn reserved(name: &str) -> bool {
    name.eq_ignore_ascii_case(".DS_Store")
        || name
            .get(..5)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(".zed-"))
            && name.get(5..).is_some_and(|suffix| {
                suffix.len() == 36
                    && Uuid::parse_str(suffix).is_ok_and(|id| id.get_version_num() == 4)
            })
}

pub fn valid(name: &str) -> bool {
    !name.is_empty()
        && !name.eq_ignore_ascii_case(".git")
        && name != "."
        && name != ".."
        && !reserved(name)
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
pub fn join(directory: &str, name: &str) -> String {
    if directory.is_empty() {
        name.to_owned()
    } else {
        format!("{directory}/{name}")
    }
}
pub fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}
pub fn leaf(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or("")
}

pub fn atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let directory = path.parent().context("Dossier absent")?;
    let temporary = directory.join(format!(".zed-{}", Uuid::new_v4()));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temporary)?;
    let result = (|| -> Result<()> {
        file.write_all(bytes)?;
        file.sync_all()?;
        if path.try_exists()? {
            local::preserve_permissions(&file, &fs::metadata(path)?)?;
        }
        fs::rename(&temporary, path)?;
        Ok(())
    })();
    if result.is_err()
        && let Err(error) = fs::remove_file(temporary)
    {
        eprintln!("Temporary file: {error}");
    }
    result
}
pub fn settings_path() -> PathBuf {
    #[cfg(target_env = "sim")]
    if let Ok(id) = std::env::var("ZED_IOS_RECOVERY_ID")
        && let Ok(id) = Uuid::parse_str(&id)
    {
        return data().join(format!("qa-settings-{id}.json"));
    }
    data().join("settings.json")
}

impl Settings {
    pub fn load() -> Result<Self> {
        home()?;
        fs::create_dir_all(data())?;
        fs::create_dir_all(projects())?;
        let path = settings_path();
        if !path.exists() {
            return Ok(Self::default());
        }
        Ok(serde_json::from_slice(&fs::read(path)?)?)
    }
    pub fn save(&self) -> Result<()> {
        home()?;
        atomic(&settings_path(), &serde_json::to_vec_pretty(self)?)
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub folder: bool,
}
pub fn sorted(mut entries: Vec<Entry>) -> Vec<Entry> {
    entries.sort_by_cached_key(|entry| (!entry.folder, entry.name.to_lowercase()));
    entries
}
pub(crate) use local::DownloadFolder;

pub fn local_projects() -> Result<Vec<String>> {
    Ok(local::Directory::open(&projects())?
        .list()?
        .finish()
        .into_iter()
        .filter(|entry| entry.folder && !entry.name.starts_with('.'))
        .map(|entry| entry.name)
        .collect())
}
pub fn check_clone_name(name: &str) -> Result<()> {
    ensure!(
        valid(name) && !name.starts_with('.') && name.trim() == name,
        "Nom de projet non valide"
    );
    ensure!(
        matches!(fs::symlink_metadata(projects().join(name)),Err(e) if e.kind()==std::io::ErrorKind::NotFound),
        "Ce nom de projet est déjà utilisé"
    );
    local::Directory::open(&projects())?.list()?.require_space()
}

pub fn clone_project(
    name: &str,
    url: &str,
    auth: &str,
    progress: &source_control::clone::Progress,
) -> Result<()> {
    check_clone_name(name)?;
    let parent = local::Directory::open(&projects())?;
    let staging = tempfile::Builder::new()
        .prefix("clone-")
        .tempdir_in(data())?;
    source_control::clone::download(&staging.path().join("project"), url, auth, progress)?;
    progress.finish()?;
    parent.install_project(staging.path(), name)
}

pub fn new_project(name: &str) -> Result<()> {
    ensure!(
        valid(name) && !name.starts_with('.'),
        "Nom de projet non valide"
    );
    local::Directory::open(&projects())?.create_folder(name)
}
pub(super) fn validate_text(bytes: &[u8]) -> Result<()> {
    ensure!(bytes.len() as u64 <= MAX, "Limite de 2 Mio");
    ensure!(!bytes.contains(&0), "Fichier binaire");
    Ok(())
}

pub fn decode(bytes: Vec<u8>) -> Result<String> {
    validate_text(&bytes)?;
    String::from_utf8(bytes).context("Fichier non UTF-8")
}
#[derive(Clone, PartialEq, Eq)]
pub enum DocumentParent {
    Untracked,
    Local(DirectoryIdentity),
    Mac(String),
}

#[derive(Clone, PartialEq, Eq)]
pub struct RenameSource {
    pub path: String,
    pub folder: bool,
    pub parent: DocumentParent,
    pub version: EntryVersion,
}
#[derive(Clone, PartialEq, Eq)]
pub enum EntryVersion {
    Local(DirectoryIdentity, std::time::SystemTime),
    Sftp {
        entry: Option<String>,
        size: Option<u64>,
        modified: Option<u32>,
        permissions: Option<u32>,
        owner: Option<u32>,
        group: Option<u32>,
    },
}

// On a generic SFTP server, renaming a child changes the parent's mtime.
// The second stat is best-effort, after acknowledgement of the rename.
pub struct ParentUpdate {
    pub relative: String,
    pub absolute: String,
    pub before: EntryVersion,
    pub after: Option<EntryVersion>,
}
#[derive(Clone)]
pub struct EntryTarget {
    pub duplicate: bool,
    pub path: String,
    // Replay must not move an entry into an unrelated replacement directory.
    pub expected: Option<DocumentParent>,
    // Only a paste can disambiguate. Also reserve names of open buffers,
    // including files which disappeared from the listing.
    pub paste: Option<Vec<String>>,
}
impl EntryTarget {
    pub fn validate(&self, source: &RenameSource) -> Result<()> {
        ensure!(!self.duplicate || self.paste.is_some(), "Collage incomplet");
        validate(&source.path)?;
        validate(&self.path)?;
        ensure!(
            !source.path.is_empty()
                && !self.path.is_empty()
                && self.path.split('/').all(|part| part.trim() == part),
            "Nom non valide ou réservé"
        );
        ensure!(
            source.path != self.path || self.paste.is_some(),
            "Saisissez un nouveau nom"
        );
        ensure!(
            !source.folder
                || !self
                    .path
                    .strip_prefix(&source.path)
                    .is_some_and(|s| s.starts_with('/')),
            "Impossible de déplacer un dossier dans lui-même"
        );
        Ok(())
    }
    pub(super) fn check_parent(
        &self,
        source: &RenameSource,
        current: &DocumentParent,
    ) -> Result<()> {
        if parent(&source.path) == parent(&self.path) {
            ensure!(current == &source.parent, STALE_RENAME);
        }
        ensure!(
            self.expected.as_ref().is_none_or(|p| p == current),
            STALE_RENAME
        );
        Ok(())
    }
    pub(super) fn choose(&self, source: &RenameSource, entries: Option<Listing>) -> Result<String> {
        self.validate(source)?;
        let cross = parent(&source.path) != parent(&self.path);
        if cross || self.duplicate {
            entries
                .as_ref()
                .context("Dossier cible non vérifié")?
                .require_space()?;
        }
        let Some(reserved) = &self.paste else {
            return Ok(self.path.clone());
        };
        let listing = entries.context("Dossier cible non vérifié")?;
        let name = leaf(&self.path);
        let occupied = |candidate: &str| {
            listing.entries.iter().any(|e| e.name == candidate)
                || reserved.iter().any(|s| s == candidate)
        };
        if !occupied(name) {
            return Ok(self.path.clone());
        }
        let stem = if source.folder {
            name
        } else {
            std::path::Path::new(name)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(name)
        };
        let extension = &name[stem.len()..];
        for i in 0..=MAX_ENTRIES + reserved.len() {
            let suffix = if i == 0 {
                String::new()
            } else {
                format!(" {i}")
            };
            let candidate = format!("{stem} copy{suffix}{extension}");
            ensure!(valid(&candidate), "Nom de destination trop long");
            if !occupied(&candidate) {
                return Ok(join(parent(&self.path), &candidate));
            }
        }
        anyhow::bail!(NAME_TAKEN)
    }
}
pub const STALE_RENAME: &str = "L’entrée a changé. Actualisez le dossier puis recommencez.";
pub const NAME_TAKEN: &str = "Ce nom est déjà utilisé dans le dossier";
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrashItem {
    pub id: String,
    pub path: String,
    pub parent: String,
    pub entry: String,
    pub folder: bool,
    pub timestamp: u64,
}
impl TrashItem {
    pub fn from_source(source: &RenameSource) -> Result<Self> {
        let (parent, entry) = match (&source.parent, &source.version) {
            (DocumentParent::Local(id), EntryVersion::Local(identity, created)) => (
                format!("{id:?}"),
                format!(
                    "{identity:?}-{}",
                    created.duration_since(std::time::UNIX_EPOCH)?.as_nanos()
                ),
            ),
            (
                DocumentParent::Mac(id),
                EntryVersion::Sftp {
                    entry: Some(entry), ..
                },
            ) => (id.clone(), entry.clone()),
            _ => anyhow::bail!("Corbeille indisponible en SFTP simple. Utilisez Ce Mac."),
        };
        Ok(Self {
            id: Uuid::new_v4().to_string(),
            path: source.path.clone(),
            parent,
            entry,
            folder: source.folder,
            timestamp: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_millis() as u64,
        })
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.path.is_empty() && Uuid::parse_str(&self.id)?.to_string() == self.id,
            STALE_RENAME
        );
        validate(&self.path)
    }
}
#[derive(Clone, Serialize)]
pub enum TrashRequest {
    List,
    Put(TrashItem),
    Restore(TrashItem),
}
#[derive(Clone)]
pub enum Operation {
    Trash(TrashRequest),
    Download(Arc<RenameSource>),
    InspectRename {
        folder: bool,
    },
    TransferEntry {
        source: Arc<RenameSource>,
        target: EntryTarget,
    },
    Search(Arc<crate::project_search::Plan>),
    List,
    Read,
    ReadImage,
    ReadTabs {
        root: String,
        paths: Vec<String>,
    },
    NewFile,
    NewFolder,
    Copy(String),
    Save {
        base: String,
        text: String,
        parent: DocumentParent,
    },
}
pub const READ_ONLY: &str = "Fichier en lecture seule. Utilisez Enregistrer sous…";

pub struct RemoteDocument {
    pub text: String,
    pub parent: DocumentParent,
    pub read_only: bool,
}

pub enum Reply {
    Trash(Vec<TrashItem>),
    Inspected(Arc<RenameSource>),
    Downloaded(Vec<entry_copy::Node>),
    Transferred {
        preview: Option<String>,
        path: String,
        parent: DocumentParent,
        updates: Vec<ParentUpdate>,
    },
    Tabs(Vec<Option<RemoteDocument>>),
    Matches(crate::project_search::Report),
    Entries(Vec<Entry>),
    Document(String, DocumentParent, bool),
    Image(crate::raster::Raster),
    Created(DocumentParent),
    Saved,
    Trust(String),
    Git(source_control::Report),
    Navigation(crate::ios::semantic::Report),
    TaskComplete,
    SessionComplete,
    Toolchains(Vec<crate::ios::toolchains::Selection>),
}

pub fn tasks_enabled(server: &Remote) -> bool {
    paired().is_some_and(|pair| {
        pair.tasks
            && server
                .paired_project
                .as_ref()
                .is_some_and(|p| p.id == pair.project_id)
    })
}

pub fn repl_enabled(server: &Remote) -> bool {
    paired().is_some_and(|pair| {
        pair.repl
            && server
                .paired_project
                .as_ref()
                .is_some_and(|p| p.id == pair.project_id)
    })
}

pub fn debug_enabled(server: &Remote) -> bool {
    paired().is_some_and(|pair| {
        pair.debug
            && server
                .paired_project
                .as_ref()
                .is_some_and(|p| p.id == pair.project_id)
    })
}

pub fn paired_request(server: &Remote, request: ssh::PairedRequest) -> Result<Reply> {
    let project = server
        .paired_project
        .as_ref()
        .context("Le profil Ce Mac est requis.")?;
    let pair = paired().context("Relancez mac-ssh.sh")?;
    ensure!(project.id == pair.project_id, "Le dossier Ce Mac a changé");
    project.request(server, pair, |remote, pin| {
        ssh::paired(remote, pin, request)
    })
}

pub fn git(project: &Project, request: source_control::Request) -> Result<source_control::Report> {
    match project {
        Project::Local(local) => {
            perform(project, "", &Operation::List, None)?;
            source_control::execute(&projects().join(&local.name), request)
        }
        Project::Server(server) => {
            ensure!(
                server.is_paired(),
                "Git distant nécessite le profil Ce Mac. Ce serveur ne fournit que SFTP."
            );
            let reply = paired_request(server, ssh::PairedRequest::Git(request))?;
            let Reply::Git(report) = reply else {
                anyhow::bail!("Connexion Git non vérifiée")
            };
            Ok(report)
        }
    }
}

pub fn perform(
    project: &Project,
    relative_path: &str,
    operation: &Operation,
    pin: Option<String>,
) -> Result<Reply> {
    if let Operation::Save { text, .. } | Operation::Copy(text) = operation {
        validate_text(text.as_bytes())?;
    }
    validate(relative_path)?;
    if let Operation::Trash(request) = operation {
        if let TrashRequest::Put(item) | TrashRequest::Restore(item) = request {
            item.validate()?;
            ensure!(item.path == relative_path, STALE_RENAME);
        }
        if let Project::Server(server) = project {
            ensure!(
                server.is_paired(),
                "Corbeille indisponible en SFTP simple. Utilisez Ce Mac."
            );
            return paired_request(server, ssh::PairedRequest::Trash(request.clone()));
        }
    }
    if let Operation::TransferEntry { source, target } = operation {
        ensure!(source.path == relative_path, STALE_RENAME);
        target.validate(source)?;
    }
    match project {
        Project::Server(server) => {
            if let Some(project) = &server.paired_project {
                let pair = current_pairing(server, paired(), pin.as_deref())?;
                return project.request(server, pair, |remote, pin| {
                    ssh::perform(remote, relative_path, operation, Some(pin))
                });
            }
            ensure!(
                pin.as_deref() != Some(CONFLICTING_PINS),
                "Empreintes SSH contradictoires. Vérifiez les réglages."
            );
            ssh::perform(server, relative_path, operation, pin)
        }
        Project::Local(project) => {
            ensure!(valid(&project.name), "Projet non valide");
            local::Directory::open(&projects())?.perform(project, relative_path, operation)
        }
    }
}

#[cfg(any(target_env = "sim", test))]
pub(crate) fn check_regressions() -> Result<()> {
    ensure!(container_path(None).is_err());
    ensure!(container_path(Some("relative".into())).is_err());
    ensure!(container_path(Some("/".into())).is_err());
    ensure!(container_path(Some("/container".into()))? == Path::new("/container"));
    let invalid = "a\0b".to_owned();
    for operation in [
        Operation::Copy(invalid.clone()),
        Operation::Save {
            parent: DocumentParent::Untracked,
            base: "original".into(),
            text: invalid,
        },
    ] {
        for project in [
            Project::local("..".into()),
            Project::Server(Remote::parse("test@host")?),
        ] {
            let error = perform(&project, "../invalid", &operation, None)
                .err()
                .context("invalid write accepted")?;
            ensure!(error.to_string() == "Fichier binaire");
        }
    }
    let mut settings = Settings::default();
    settings
        .pins
        .insert("[Build.example]:22".into(), "known".into());
    for address in [
        "bob@mac/projects/%2e%2e/shared",
        "ssh://bob@mac/projects/.%2E/shared",
        "bob@mac/projects/%2e/shared",
        "bob@mac/projects/Été 2026",
        "b%6fb@mac/projects",
        "bob@mac/work/one\ttwo",
        "bob@mac/work/current/../shared",
        "ssh://bob@mac/../shared",
        "bob@mac/work/./shared",
        "bob@mac/work/.",
        "bob@mac/work/..",
        "bob@mac/work//shared",
        "bob@mac/work\\shared",
        "bob@mac/work ",
        " bob@mac/work",
        "bob@mac/work\u{a0}",
        "bob@mac/work\u{85}",
        "bob@mac/work\u{7f}",
        "bob@mac/work\0",
        "bo\tb@mac/work",
        "bob@m\rac/work",
        "bob@mac/work\n",
        "bob:@mac/work",
        "bob@mac:/work",
        "bob@mac:0/work",
        "ssh://bob@mac:000",
        "ssh://ssh://bob@mac/work",
    ] {
        ensure!(
            Remote::parse(address).is_err(),
            "Accepted invalid SSH address: {address:?}"
        );
    }
    ensure!(Remote::parse("ssh://bob@mac/projects/shared")?.root == "/projects/shared");
    ensure!(Remote::parse("bob@mac")?.root == ".");
    ensure!(Remote::parse("bob@mac")?.port == 22);
    ensure!(Remote::parse("bob@mac:65535")?.port == 65535);
    ensure!(Remote::parse("bob@mac/")?.root == "/");
    let simple = Remote::parse("ssh://bob@[::1]:2222/work/.config/v1.2/")?;
    ensure!(simple.host == "::1" && simple.port == 2222 && simple.root == "/work/.config/v1.2/");
    let manual = Remote::parse("test@build.example")?;
    let session = Remote::parse("test@build.example")?;
    ensure!(session.canonical_root.set("/resolved".into()).is_ok());
    ensure!(session != manual && session.same_profile(&manual));
    ensure!(!session.same_profile(&Remote::parse("test@build.example/other")?));
    ensure!(!session.same_profile(&Remote::parse("other@build.example")?));
    ensure!(!session.same_profile(&Remote::parse("test@build.example:2222")?));
    ensure!(pin(&manual, &settings).as_deref() == Some("known"));
    ensure!(pin(&Remote::parse("test@build.example:2222")?, &settings).is_none());
    ensure!(endpoint("0:0:0:0:0:0:0:1", 22) == endpoint("::1", 22));
    settings.pins.insert(manual.endpoint(), "other".into());
    let conflict = pin(&manual, &settings);
    ensure!(conflict.as_deref() == Some(CONFLICTING_PINS));
    ensure!(perform(&Project::Server(manual), "", &Operation::List, conflict).is_err());
    check_pairing()?;
    let cache = br#"[
        {"label":"first","host":"one","user":"bob","port":22,"root":"."},
        {"label":3,"host":"two","user":"bob","port":22,"root":"."},
        {"label":"last","host":"three","user":"bob","port":22,"root":"/code"}
    ]"#;
    let (profiles, incomplete) = parse_imported(cache)?;
    ensure!(incomplete);
    ensure!(
        profiles
            .iter()
            .map(|remote| remote.label.as_str())
            .eq(["first", "last"])
    );
    ensure!(!parse_imported(&serde_json::to_vec(&profiles)?)?.1);
    ensure!(parse_imported(b"{").is_err());
    ssh::regressions::check()?;
    let root = std::env::temp_dir().join(Uuid::new_v4().to_string());
    fs::create_dir(&root)?;
    let result = local::check_isolation(&root);
    fs::remove_dir_all(&root)?;
    result
}

#[derive(Deserialize)]
pub struct Pairing {
    #[serde(default)]
    pub tasks: bool,
    #[serde(default)]
    pub debug: bool,
    #[serde(default)]
    pub repl: bool,
    pub server: Remote,
    pub pin: String,
    pub expires: u64,
    project_id: String,
    preserves_metadata: bool,
}
fn parse_pairing(bytes: &[u8], now: u64) -> Option<Pairing> {
    use base64::{Engine, engine::general_purpose::STANDARD_NO_PAD};
    let mut pair: Pairing = serde_json::from_slice(bytes).ok()?;
    let digest = STANDARD_NO_PAD
        .decode(pair.pin.strip_prefix("SHA256:")?)
        .ok()?;
    if !pair.preserves_metadata
        || pair.server.host != "127.0.0.1"
        || pair.server.user != "duo"
        || pair.server.label != "Ce Mac"
        || pair.server.root != "/"
        || pair.server.port == 0
        || pair.project_id.len() != 64
        || !pair.project_id.bytes().all(|byte| byte.is_ascii_hexdigit())
        || digest.len() != 32
        || pair.expires <= now
        || pair.expires - now > 3600
    {
        return None;
    }
    pair.server.paired_project = Some(Arc::new(PairedProject {
        id: pair.project_id.clone(),
        port: AtomicU16::new(pair.server.port),
    }));
    Some(pair)
}

pub fn paired() -> Option<Pairing> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs();
    parse_pairing(&fs::read(data().join("mac.json")).ok()?, now)
}

fn current_pairing(server: &Remote, pair: Option<Pairing>, pin: Option<&str>) -> Result<Pairing> {
    let pair = pair.context("Session Ce Mac expirée. Relancez mac-ssh.sh puis réessayez.")?;
    ensure!(
        server
            .paired_project
            .as_ref()
            .is_some_and(|project| project.id == pair.project_id),
        "Le dossier Ce Mac a changé. Relancez mac-ssh.sh avec le dossier d’origine."
    );
    ensure!(
        pin == Some(pair.pin.as_str()),
        "Clé du serveur modifiée. Connexion refusée. Réessayez."
    );
    Ok(pair)
}

impl PairedProject {
    fn request(
        &self,
        server: &Remote,
        mut pair: Pairing,
        perform: impl FnOnce(&Remote, String) -> Result<Reply>,
    ) -> Result<Reply> {
        pair.server.canonical_root = server.canonical_root.clone();
        let reply = perform(&pair.server, pair.pin)?;
        if !matches!(reply, Reply::Trust(_)) {
            self.port.store(pair.server.port, Ordering::Relaxed);
        }
        Ok(reply)
    }
}

// None starts first-use verification, so conflicting legacy pins must
// have a distinct, non-authenticating value until the settings are repaired.
const CONFLICTING_PINS: &str = "";

pub fn pin(remote: &Remote, settings: &Settings) -> Option<String> {
    if remote.paired_project.is_some() {
        // A new explicit Save or Save As may resume the same project after
        // mac-ssh.sh rotates its port and key. Never reuse an endpoint pin.
        return paired().map(|pair| pair.pin);
    }
    let target = remote.endpoint();
    let mut matching = settings.pins.iter().filter_map(|(key, value)| {
        let (host, port) = key.strip_prefix('[')?.rsplit_once("]:")?;
        (endpoint(host, port.parse().ok()?) == target).then_some(value)
    });
    let first = matching.next()?;
    if matching.any(|other| other != first) {
        return Some(CONFLICTING_PINS.to_owned());
    }
    Some(first.clone())
}
fn parse_imported(bytes: &[u8]) -> Result<(Vec<Remote>, bool)> {
    let rows: Vec<&serde_json::value::RawValue> = serde_json::from_slice(bytes)?;
    let mut profiles = Vec::new();
    let mut incomplete = false;
    for row in rows {
        match serde_json::from_str(row.get()) {
            Ok(profile) => profiles.push(profile),
            Err(_) => incomplete = true,
        }
    }
    Ok((profiles, incomplete))
}

pub fn imported() -> Vec<Remote> {
    let imported = match fs::read(data().join("imported.json")) {
        Ok(bytes) => parse_imported(&bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(error) => Err(error.into()),
    };
    match imported {
        Ok((profiles, incomplete)) => {
            if incomplete {
                eprintln!("Import SSH incomplet. Certains profils sont illisibles.");
            }
            profiles
        }
        Err(_) => {
            eprintln!("Import SSH indisponible. Vérifiez le fichier des profils.");
            Vec::new()
        }
    }
}

#[cfg(any(target_env = "sim", test))]
fn check_pairing() -> Result<()> {
    let pin = format!("SHA256:{}", "A".repeat(43));
    let mut profile = serde_json::json!({"server":{"host":"127.0.0.1","user":"duo","label":"Ce Mac","root":"/","port":1234},"expires":200,"pin":pin});
    let parse = |value: &serde_json::Value, now| parse_pairing(value.to_string().as_bytes(), now);
    ensure!(parse(&profile, 100).is_none());
    profile["project_id"] = "a".repeat(64).into();
    ensure!(parse(&profile, 100).is_none());
    profile["preserves_metadata"] = true.into();
    let old = parse(&profile, 100).context("valid pairing")?;
    ensure!(old.server.paired_project.is_some() && parse(&profile, 200).is_none());
    ensure!(current_pairing(&old.server, None, Some(&pin)).is_err());
    let ordinary: Remote = serde_json::from_value(profile["server"].clone())?;
    ensure!(ordinary != old.server);
    profile["server"]["port"] = 2345.into();
    let new_pin = format!("SHA256:{}A", "B".repeat(42));
    profile["pin"] = new_pin.clone().into();
    ensure!(current_pairing(&old.server, parse(&profile, 100), None).is_err());
    ensure!(current_pairing(&old.server, parse(&profile, 100), Some(&pin)).is_err());
    let Project::Server(active) = Project::Server(old.server.clone()).for_open() else {
        anyhow::bail!("missing active server")
    };
    ensure!(active.canonical_root.set("/".into()).is_ok());
    let snapshot = active.clone();
    let project = snapshot
        .paired_project
        .as_ref()
        .context("missing pairing")?;
    let refreshed = parse(&profile, 100).context("renewed pairing")?.server;
    ssh::regressions::check_paired(&active, &refreshed)?;
    let retry = || current_pairing(&snapshot, parse(&profile, 100), Some(&new_pin));
    ensure!(
        project
            .request(&snapshot, retry()?, |_, _| anyhow::bail!("failed"))
            .is_err()
    );
    ensure!(active.endpoint() == "[127.0.0.1]:1234" && !active.same_profile(&refreshed));
    project.request(&snapshot, retry()?, |remote, pin| {
        ensure!(remote.port == 2345 && pin == new_pin);
        ensure!(Arc::ptr_eq(&remote.canonical_root, &active.canonical_root));
        Ok(Reply::Saved)
    })?;
    ensure!(active.endpoint() == "[127.0.0.1]:2345" && active.same_profile(&refreshed));
    ensure!(old.server.endpoint() == "[127.0.0.1]:1234");
    profile["project_id"] = "b".repeat(64).into();
    ensure!(current_pairing(&old.server, parse(&profile, 100), Some(&new_pin)).is_err());
    let saved = serde_json::to_value(&old.server)?;
    ensure!(saved == serde_json::to_value(&ordinary)?);
    profile["server"]["user"] = "other".into();
    ensure!(parse(&profile, 100).is_none());
    Ok(())
}
