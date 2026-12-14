use crate::storage::{self, DocumentParent, Operation, Remote, Reply};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD_NO_PAD};
use russh::{
    client,
    keys::{
        PrivateKey, PrivateKeyWithHashAlg, PublicKeyBase64, PublicKeyOrCertificate,
        ssh_key::private::Ed25519Keypair,
    },
};
use russh_sftp::{
    client::{RawSftpSession, SftpSession, error::Error as SftpError},
    protocol::{FileAttributes, OpenFlags, SftpString},
};
use security_framework::passwords::{get_generic_password, set_generic_password};
use sha2::{Digest, Sha256};
use std::{
    sync::{Arc, OnceLock},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    time::{Instant, timeout, timeout_at},
};
use zeroize::Zeroizing;

fn identity() -> Result<PrivateKey> {
    let service = "org.local.zed.ios.ssh";
    let seed = match get_generic_password(service, "ed25519") {
        Ok(value) => Zeroizing::new(value),
        Err(error) if error.code() == -25300 => {
            let value = Zeroizing::new(rand::random::<[u8; 32]>().to_vec());
            set_generic_password(service, "ed25519", &value).context("Trousseau indisponible")?;
            value
        }
        Err(error) => return Err(error.into()),
    };
    Ok(Ed25519Keypair::from_seed(seed.as_slice().try_into()?).into())
}
pub fn public_key() -> Result<String> {
    Ok(identity()?.public_key().to_openssh()?)
}

struct CheckHost {
    closed: Arc<tokio::sync::Notify>,
    pin: Option<String>,
    observed: Arc<OnceLock<String>>,
}
impl client::Handler for CheckHost {
    type Error = russh::Error;
    async fn channel_close(
        &mut self,
        _: russh::ChannelId,
        _: &mut client::Session,
    ) -> Result<(), Self::Error> {
        self.closed.notify_one();
        Ok(())
    }
    async fn check_server_key(
        &mut self,
        server: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let PublicKeyOrCertificate::PublicKey { key, .. } = server else {
            return Ok(false);
        };
        let digest = Sha256::digest(key.public_key_bytes());
        let fingerprint = format!("SHA256:{}", STANDARD_NO_PAD.encode(digest));
        self.observed.get_or_init(|| fingerprint.clone());
        Ok(self.pin.as_ref() == Some(&fingerprint))
    }
}

pub fn perform(
    server: &Remote,
    path: &str,
    operation: &Operation,
    pin: Option<String>,
) -> Result<Reply> {
    run_request(request(server, path, operation, pin, None))
}

fn run_request<T>(request: impl Future<Output = Result<T>>) -> Result<T> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let result = runtime.block_on(request);
    // Name resolution can outlive its cancelled future on Tokio's blocking
    // pool. Dropping the runtime synchronously would wait for that lookup.
    runtime.shutdown_background();
    result
}

async fn read(session: &SftpSession, path: &str) -> Result<String> {
    Ok(read_with_attributes(session, path).await?.0)
}

async fn read_with_attributes(
    session: &SftpSession,
    path: &str,
) -> Result<(String, FileAttributes)> {
    let attributes = session.symlink_metadata(path).await?;
    ensure!(
        attributes.is_regular() && attributes.len() <= storage::MAX,
        "Fichier non standard ou supérieur à 2 Mio"
    );
    let mut file = session.open(path).await?;
    let opened_size = match file.metadata().await {
        Ok(opened) => {
            ensure!(
                opened.permissions.is_none() || opened.is_regular(),
                "Fichier distant non standard"
            );
            opened.size
        }
        Err(SftpError::Status(status))
            if status.status_code == russh_sftp::protocol::StatusCode::OpUnsupported =>
        {
            None
        }
        Err(error) => return Err(error.into()),
    };
    let expected = opened_size
        .or(attributes.size)
        .context("Taille distante inconnue")?;
    ensure!(
        expected <= storage::MAX && attributes.size.is_none_or(|size| size == expected),
        "Taille du fichier distant modifiée"
    );
    let mut bytes = Vec::new();
    (&mut file)
        .take(storage::MAX + 1)
        .read_to_end(&mut bytes)
        .await?;
    file.close().await?;
    ensure!(
        bytes.len() as u64 == expected,
        "Lecture SFTP incomplète ou fichier modifié"
    );
    Ok((storage::decode(bytes)?, attributes))
}

const ACCESS_ERROR: &str =
    "Impossible de conserver le propriétaire, le groupe ou les droits. Enregistrez une copie.";

#[derive(PartialEq, Eq)]
struct FileAccess {
    owner: (u32, u32),
    mode: u32,
}

impl FileAccess {
    fn from_attributes(attributes: &FileAttributes) -> Result<Self> {
        ensure!(attributes.is_regular(), ACCESS_ERROR);
        let mode = attributes.permissions.context(ACCESS_ERROR)? & 0o777;
        ensure!(mode & 0o200 != 0, storage::READ_ONLY);
        Ok(Self {
            owner: attributes.uid.zip(attributes.gid).context(ACCESS_ERROR)?,
            mode,
        })
    }

    fn check_private_stage(&self, attributes: &FileAttributes) -> Result<()> {
        let staged = Self::from_attributes(attributes)?;
        ensure!(
            staged.owner == self.owner && staged.mode & 0o077 == 0,
            ACCESS_ERROR
        );
        Ok(())
    }
}

async fn create(
    session: &SftpSession,
    path: &str,
) -> Result<russh_sftp::client::fs::File, SftpError> {
    let mut attributes = FileAttributes::empty();
    attributes.permissions = Some(0o600);
    session
        .open_with_flags_and_attributes(
            path,
            OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::EXCLUDE,
            attributes,
        )
        .await
}

pub enum PairedRequest {
    Toolchains(serde_json::Value),
    Debug(crate::ios::debug::Request),
    Repl(crate::ios::repl::Request),
    Notebook(crate::ios::notebook::Request),
    Tasks(crate::ios::tasks::Request),
    Trash(storage::TrashRequest),
    Git(crate::source_control::Request),
    Navigation(crate::ios::semantic::Request),
}

pub fn paired(server: &Remote, pin: String, command: PairedRequest) -> Result<Reply> {
    ensure!(server.is_paired(), "Profil Ce Mac requis");
    run_request(request(
        server,
        "",
        &Operation::List,
        Some(pin),
        Some(command),
    ))
}

async fn request(
    server: &Remote,
    relative_path: &str,
    operation: &Operation,
    pin: Option<String>,
    service: Option<PairedRequest>,
) -> Result<Reply> {
    let deadline = Instant::now() + Duration::from_secs(20);
    let observed = Arc::new(OnceLock::new());
    let closed = Arc::new(tokio::sync::Notify::new());
    let check = CheckHost {
        closed: closed.clone(),
        pin: pin.clone(),
        observed: observed.clone(),
    };
    let result = timeout_at(
        deadline,
        client::connect(
            Arc::new(client::Config::default()),
            (server.host.as_str(), server.port),
            check,
        ),
    )
    .await
    .context("Délai SSH dépassé")?;
    if let Some(fingerprint) = observed.get() {
        match pin {
            None => return Ok(Reply::Trust(fingerprint.clone())),
            Some(expected) if expected != *fingerprint => {
                bail!("Clé du serveur modifiée. Connexion refusée.")
            }
            _ => {}
        }
    }
    let mut ssh = result.context("Connexion SSH impossible")?;
    let stream = timeout_at(deadline, async {
        let key = PrivateKeyWithHashAlg::new(Arc::new(identity()?), None);
        ensure!(
            ssh.authenticate_publickey(server.user.clone(), key)
                .await?
                .success(),
            "Clé refusée. Autorisez la clé publique de cet iPhone."
        );
        let channel = ssh.channel_open_session().await?;
        let subsystem = match &service {
            Some(PairedRequest::Trash(_)) => "zed-trash",
            Some(PairedRequest::Git(_)) => "zed-git",
            Some(PairedRequest::Toolchains(_)) => "zed-toolchains",
            Some(PairedRequest::Notebook(_) | PairedRequest::Repl(_)) => "zed-repl",
            Some(PairedRequest::Debug(_)) => "zed-debug",
            Some(PairedRequest::Tasks(_)) => "zed-tasks",
            Some(PairedRequest::Navigation(_)) => "zed-navigation",
            None => "sftp",
        };
        channel.request_subsystem(true, subsystem).await?;
        anyhow::Ok(channel.into_stream())
    })
    .await
    .context("Délai SSH dépassé")??;
    let result = if let Some(PairedRequest::Debug(request)) = service {
        request.exchange(stream).await
    } else if let Some(PairedRequest::Notebook(request)) = service {
        request.exchange(stream).await
    } else if let Some(PairedRequest::Repl(request)) = service {
        request.exchange(stream).await
    } else if let Some(PairedRequest::Tasks(request)) = service {
        request.exchange(stream).await
    } else if let Some(request) = service {
        let (data, limit, service_name) = match &request {
            PairedRequest::Tasks(_)
            | PairedRequest::Debug(_)
            | PairedRequest::Repl(_)
            | PairedRequest::Notebook(_) => {
                unreachable!()
            }
            PairedRequest::Trash(q) => (serde_json::to_vec(q)?, 16384, "Corbeille"),
            PairedRequest::Git(q) => (serde_json::to_vec(q)?, 16384, "Git"),
            PairedRequest::Toolchains(q) => (serde_json::to_vec(q)?, 8192, "Environnements"),
            PairedRequest::Navigation(q) => (serde_json::to_vec(q)?, 4 * 1024 * 1024, "Navigation"),
        };
        timeout_at(deadline, async {
            let mut stream = stream;
            ensure!(data.len() <= limit, "Requête {service_name} trop longue");
            stream.write_all(&(data.len() as u32).to_be_bytes()).await?;
            stream.write_all(&data).await?;
            stream.flush().await?;
            let size = stream.read_u32().await.with_context(|| {
                format!("{service_name} indisponible. Relancez le serveur Mac mis à jour.")
            })? as usize;
            ensure!(
                size <= 2 * 1024 * 1024,
                "Réponse {service_name} trop longue"
            );
            let mut data = vec![0; size];
            stream.read_exact(&mut data).await?;
            let result = match request {
                PairedRequest::Tasks(_)
                | PairedRequest::Debug(_)
                | PairedRequest::Repl(_)
                | PairedRequest::Notebook(_) => {
                    unreachable!()
                }
                PairedRequest::Trash(_) => {
                    serde_json::from_slice::<Result<_, String>>(&data)?.map(Reply::Trash)
                }
                PairedRequest::Git(_) => {
                    serde_json::from_slice::<Result<_, String>>(&data)?.map(Reply::Git)
                }
                PairedRequest::Toolchains(_) => {
                    serde_json::from_slice::<Result<_, String>>(&data)?.map(Reply::Toolchains)
                }
                PairedRequest::Navigation(_) => {
                    serde_json::from_slice::<Result<_, String>>(&data)?.map(Reply::Navigation)
                }
            };
            result.map_err(anyhow::Error::msg)
        })
        .await
        .with_context(|| format!("Délai {service_name} dépassé."))?
    } else if matches!(
        operation,
        Operation::Search(_)
            | Operation::ReadImage
            | Operation::List
            | Operation::NewFile
            | Operation::NewFolder
            | Operation::InspectRename { .. }
            | Operation::Download(_)
            | Operation::TransferEntry { .. }
    ) {
        let session = RawSftpSession::new(stream);
        let result = directory_before(&session, server, relative_path, operation, deadline).await;
        if let Err(error) = session.close_session() {
            eprintln!("SFTP close: {error}");
        }
        result
    } else {
        let session = timeout_at(deadline, SftpSession::new(stream))
            .await
            .context("Délai SSH dépassé")?
            .context("Service SFTP indisponible")?;
        let result = transfer_before(&session, server, relative_path, operation, deadline).await;
        if let Err(error) = session.close().await {
            eprintln!("SFTP close: {error}");
        }
        result
    };
    finish(result, async move {
        // A peer may close the transport on SFTP EOF. On a shared SSH
        // service only the channel closes. Bound the wait for either event.
        tokio::select! {
            outcome = &mut ssh => {
                if let Err(error) = outcome && !matches!(error, russh::Error::Disconnect) {
                    eprintln!("SSH end: {error}");
                }
                return
            }
            _ = closed.notified() => {},
            _ = tokio::time::sleep(Duration::from_millis(80)) => {},
        }
        if !ssh.is_closed()
            && let Err(error) = ssh
                .disconnect(russh::Disconnect::ByApplication, "", "")
                .await
        {
            eprintln!("SSH close: {error}");
        }
        // disconnect() only enqueues the request. Let russh drain it before
        // this operation drops its current-thread Tokio runtime.
        match tokio::time::timeout(Duration::from_millis(500), ssh).await {
            Ok(Ok(()) | Err(russh::Error::Disconnect)) => {}
            Ok(Err(error)) => eprintln!("SSH disconnect: {error}"),
            Err(_) => eprintln!("SSH disconnect timed out"),
        }
    })
    .await
}

async fn finish(result: Result<Reply>, close: impl Future<Output = ()>) -> Result<Reply> {
    if timeout(Duration::from_millis(650), close).await.is_err() {
        eprintln!("SSH close timed out");
    }
    result
}

fn protocol_path(path: SftpString) -> Result<String> {
    let path = String::from_utf8(path.into_bytes()).context("Chemin distant non UTF-8")?;
    // Without russh-sftp's raw-string feature, deserialization has already
    // replaced bad bytes. Neither spelling can be selected unambiguously.
    if std::any::TypeId::of::<SftpString>() == std::any::TypeId::of::<String>() {
        ensure!(
            !path.contains(char::REPLACEMENT_CHARACTER),
            "Chemin SFTP ambigu"
        );
    }
    ensure!(!path.contains('\0'), "Chemin SFTP non valide");
    Ok(path)
}

fn home_relative(home: &str, configured: &str) -> String {
    let relative = configured.trim_start_matches('~').trim_start_matches('/');
    if relative.is_empty() {
        home.to_owned()
    } else {
        format!("{}/{relative}", home.trim_end_matches('/'))
    }
}

enum Stage {
    Opening(String),
    Owned(String),
}

#[derive(Default)]
struct PendingWrite {
    staged: Option<Stage>,
    destination: Option<(String, DocumentParent)>,
}

async fn transfer_before(
    session: &SftpSession,
    server: &Remote,
    path: &str,
    operation: &Operation,
    deadline: Instant,
) -> Result<Reply> {
    // Keep ownership outside the timed future so cancellation can still
    // remove an acknowledged exclusive create and reconcile a lost reply.
    let mut pending = PendingWrite::default();
    let result = timeout_at(
        deadline,
        transfer(session, server, path, operation, &mut pending),
    )
    .await
    .context("Délai SSH dépassé")
    .and_then(|result| result);
    if result.is_ok() {
        return result;
    }
    let staged = match pending.staged {
        None => return result,
        // A lost OPEN reply gives us no proof that we own this name.
        Some(Stage::Opening(path)) => {
            return result.with_context(|| {
                format!("Création temporaire incertaine. Vérifiez sur le serveur : {path}")
            });
        }
        Some(Stage::Owned(path)) => path,
    };

    if let Some((destination, parent)) = pending.destination {
        let reconciliation = timeout(Duration::from_secs(2), async {
            if session.try_exists(&staged).await? {
                return Ok(None);
            }
            let actual = read(session, &destination).await?;
            match operation {
                Operation::Copy(text) if actual == *text => Ok(Some(Reply::Created(parent))),
                Operation::Save { text, .. } if actual == *text => Ok(Some(Reply::Saved)),
                _ => Err(anyhow::anyhow!("Contenu distant différent")),
            }
        })
        .await;
        match reconciliation {
            Ok(Ok(Some(reply))) => return Ok(reply),
            Ok(Ok(None)) => {}
            _ => {
                return result.context(
                    "Résultat incertain. Vérifiez le fichier distant avant de réessayer.",
                );
            }
        }
    }
    match timeout(Duration::from_secs(1), session.remove_file(&staged)).await {
        Ok(Ok(())) => result,
        _ => result.with_context(|| {
            format!("Nettoyage SFTP non confirmé. Vérifiez sur le serveur : {staged}")
        }),
    }
}

async fn directory_before(
    session: &RawSftpSession,
    server: &Remote,
    relative: &str,
    operation: &Operation,
    deadline: Instant,
) -> Result<Reply> {
    let mut pending = None;
    let mut result = timeout_at(
        deadline,
        directory_request(session, server, relative, operation, &mut pending),
    )
    .await
    .context("Délai SSH dépassé")
    .and_then(|result| result);
    if let Ok(Reply::Transferred { updates, .. }) = &mut result {
        for update in updates {
            // A missing second stat must not turn a confirmed rename into an error.
            if let Ok(Ok(response)) =
                timeout(Duration::from_millis(650), session.lstat(&update.absolute)).await
                && response.attrs.is_dir()
            {
                update.after = Some(sftp_version(&response.attrs, None));
            }
        }
    }
    let Some(path) = pending else {
        return result;
    };
    if matches!(operation,Operation::TransferEntry {target,..} if target.duplicate) {
        return result.with_context(||format!("Copie non confirmée. Vérifiez la destination et le nom temporaire {path} avant de réessayer."));
    }
    if matches!(operation, Operation::TransferEntry { .. }) {
        return result.context("Résultat du renommage incertain. Actualisez le dossier puis vérifiez les deux noms avant de réessayer.");
    }
    // A name alone cannot prove ownership after a lost response. Refresh
    // its status for the notice, but never remove or adopt the destination.
    if timeout(Duration::from_secs(2), session.lstat(path))
        .await
        .is_ok_and(|status| status.is_ok())
    {
        result.context("Création incertaine. Une entrée existe à ce nom. Actualisez le dossier avant de réessayer.")
    } else {
        result.context("Création incertaine. Actualisez le dossier avant de réessayer.")
    }
}

async fn directory_request(
    session: &RawSftpSession,
    server: &Remote,
    relative: &str,
    operation: &Operation,
    pending: &mut Option<String>,
) -> Result<Reply> {
    session.init().await.context("Service SFTP indisponible")?;
    let canonicalize = async |path: &str| {
        let file = session
            .realpath(path)
            .await?
            .files
            .into_iter()
            .next()
            .context("Chemin distant absent")?;
        protocol_path(file.filename)
    };
    if let Operation::Search(plan) = operation {
        return plan
            .run(
                async |relative: &str| {
                    let path = resolve(server, relative, &Operation::List, &canonicalize).await?;
                    Ok(list(session, &path).await?.finish())
                },
                async |relative: &str| {
                    let path = resolve(server, relative, &Operation::Read, &canonicalize).await?;
                    search_text(session, &path).await
                },
            )
            .await
            .map(Reply::Matches);
    }
    let path = resolve(server, relative, operation, &canonicalize).await?;
    if matches!(operation, Operation::ReadImage) {
        let (bound, _) = document_path(server, path, operation, canonicalize).await?;
        let bytes = read_bytes(session, &bound, crate::raster::MAX_FILE, false).await?;
        return Ok(Reply::Image(crate::raster::decode(&bytes)?));
    }
    if matches!(operation, Operation::List) {
        return Ok(Reply::Entries(list(session, &path).await?.finish()));
    }
    if matches!(
        operation,
        Operation::InspectRename { .. } | Operation::Download(_) | Operation::TransferEntry { .. }
    ) {
        return rename_entry(
            session,
            server,
            relative,
            path,
            operation,
            pending,
            canonicalize,
        )
        .await;
    }
    // The high-level read_dir collects every batch before returning.
    let parent = storage::parent(&path);
    list(session, if parent.is_empty() { "/" } else { parent })
        .await?
        .require_space()?;
    let (path, parent) = document_path(server, path, operation, canonicalize).await?;
    *pending = Some(path.clone());
    // An exclusive OPEN publishes an empty file without any data writes.
    // Once acknowledged, even a failed CLOSE can leave the entry in place.
    let created = match operation {
        Operation::NewFile => {
            let mut attributes = FileAttributes::empty();
            attributes.permissions = Some(0o600);
            session
                .open(
                    path,
                    OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::EXCLUDE,
                    attributes,
                )
                .await
                .map(Some)
        }
        Operation::NewFolder => session
            .mkdir(path, FileAttributes::empty())
            .await
            .map(|_| None),
        _ => bail!("Opération de dossier non valide"),
    };
    match created {
        Ok(Some(file)) => {
            session.close(file.handle).await?;
        }
        Ok(None) => {}
        Err(error) => {
            if matches!(error, SftpError::Status(_)) {
                *pending = None;
            }
            return Err(error.into());
        }
    }
    *pending = None;
    Ok(Reply::Created(parent))
}

fn sftp_version(a: &FileAttributes, entry: Option<String>) -> storage::EntryVersion {
    // Paired directories already have a durable identity. A rename within the
    // folder itself updates size/mtime without replacing the directory.
    let stable_folder = a.is_dir() && entry.is_some();
    storage::EntryVersion::Sftp {
        entry,
        size: if stable_folder { None } else { a.size },
        modified: if stable_folder { None } else { a.mtime },
        permissions: a.permissions,
        owner: a.uid,
        group: a.gid,
    }
}

// Use plain SSH_FXP_RENAME (SFTP v3). The POSIX extension used for saves
// would replace an existing destination, including one created concurrently.
async fn rename_entry(
    session: &RawSftpSession,
    server: &Remote,
    relative: &str,
    path: String,
    operation: &Operation,
    pending: &mut Option<String>,
    canonicalize: impl AsyncFn(&str) -> Result<String>,
) -> Result<Reply> {
    use russh_sftp::protocol::StatusCode;
    let folder = match operation {
        Operation::InspectRename { folder } => *folder,
        Operation::TransferEntry { source, .. } | Operation::Download(source) => source.folder,
        _ => bail!("Opération invalide"),
    };
    ensure!(!relative.is_empty(), storage::STALE_RENAME);
    let (from, parent, entry) = if server.is_paired() {
        let bound = canonicalize(&format!("//rename{path}"))
            .await
            .context("Renommage indisponible. Relancez le serveur Mac mis à jour.")?;
        let (directory, stamp) = bound
            .strip_prefix("//")
            .and_then(|b| b.strip_suffix(&path))
            .and_then(|p| p.split_once(':'))
            .context("Identité Mac absente")?;
        ensure!(
            [directory, stamp]
                .iter()
                .all(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit())),
            "Identité Mac non valide"
        );
        (
            bound.clone(),
            DocumentParent::Mac(directory.into()),
            Some(stamp.to_owned()),
        )
    } else {
        (path.clone(), DocumentParent::Untracked, None)
    };
    let a = session.lstat(&from).await?.attrs;
    ensure!(
        if folder { a.is_dir() } else { a.is_regular() },
        storage::STALE_RENAME
    );
    let current = storage::RenameSource {
        path: relative.to_owned(),
        folder,
        parent,
        version: sftp_version(&a, entry),
    };
    if let Operation::Download(source) = operation {
        ensure!(current == **source, storage::STALE_RENAME);
        let nodes = copy_snapshot(session, server, &path, folder, &canonicalize).await?;
        ensure!(
            copy_snapshot(session, server, &path, folder, &canonicalize).await? == nodes,
            storage::STALE_RENAME
        );
        // Re-stat the bound source after both reads, including the Mac identity.
        let after = session.lstat(&from).await?.attrs;
        ensure!(
            sftp_version(&after, None) == sftp_version(&a, None),
            storage::STALE_RENAME
        );
        return Ok(Reply::Downloaded(nodes));
    }
    let Operation::TransferEntry { source, target } = operation else {
        return Ok(Reply::Inspected(Arc::new(current)));
    };
    ensure!(current == **source, storage::STALE_RENAME);
    let requested = resolve(server, &target.path, &Operation::NewFile, &canonicalize).await?;
    let absolute_parent = storage::parent(&requested);
    let absolute_parent = if absolute_parent.is_empty() {
        "/"
    } else {
        absolute_parent
    };
    let (_, expected) = document_path(
        server,
        requested.clone(),
        &Operation::NewFile,
        &canonicalize,
    )
    .await?;
    target.check_parent(source, &expected)?;
    let entries =
        if target.paste.is_some() || storage::parent(&target.path) != storage::parent(relative) {
            Some(list(session, absolute_parent).await?)
        } else {
            None
        };
    let new = target.choose(source, entries)?;
    let dest = format!(
        "{}/{}",
        absolute_parent.trim_end_matches('/'),
        storage::leaf(&new)
    );
    let (to, parent) = document_path(server, dest, &Operation::NewFile, &canonicalize).await?;
    ensure!(parent == expected, storage::STALE_RENAME);
    match session.lstat(&to).await {
        Ok(_) => bail!(storage::NAME_TAKEN),
        Err(SftpError::Status(s)) if s.status_code == StatusCode::NoSuchFile => {}
        Err(e) => return Err(e.into()),
    }
    let mut updates = Vec::new();
    if !server.is_paired() {
        for (dir, absolute) in [
            (storage::parent(relative), storage::parent(&path)),
            (storage::parent(&new), absolute_parent),
        ] {
            if dir.is_empty()
                || updates
                    .iter()
                    .any(|u: &storage::ParentUpdate| u.relative == dir)
            {
                continue;
            }
            let a = session.lstat(absolute).await?.attrs;
            ensure!(a.is_dir(), storage::STALE_RENAME);
            updates.push(storage::ParentUpdate {
                relative: dir.to_owned(),
                absolute: absolute.to_owned(),
                before: sftp_version(&a, None),
                after: None,
            });
        }
    }
    if target.duplicate {
        let nodes = copy_snapshot(session, server, &path, folder, &canonicalize).await?;
        let temp_name = format!(".zed-{}", uuid::Uuid::new_v4());
        let stage = format!("{}/{}", absolute_parent.trim_end_matches('/'), temp_name);
        let (bound, owner) =
            document_path(server, stage.clone(), &Operation::NewFile, &canonicalize).await?;
        ensure!(owner == parent, storage::STALE_RENAME);
        // Use the entry identity, not just its name, for publication and
        // rollback on a paired Mac. Other servers can check type and bytes.
        let bind = async |raw: &str| -> Result<String> {
            if !server.is_paired() {
                return Ok(raw.to_owned());
            }
            let ticket = canonicalize(&format!("//rename{raw}")).await?;
            let proof = ticket
                .strip_prefix("//")
                .and_then(|p| p.strip_suffix(raw))
                .and_then(|s| s.split_once(':'))
                .context("Identité temporaire absente")?;
            ensure!(
                [proof.0, proof.1]
                    .iter()
                    .all(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit())),
                storage::STALE_RENAME
            );
            Ok(ticket)
        };
        let mut created = Vec::new();
        let mut unbound = false;
        *pending = Some(temp_name);
        let build = async {
            for node in &nodes {
                let name = node.at(&stage);
                let name = if node.relative.is_empty() {
                    bound.clone()
                } else {
                    let dir = storage::parent(&name);
                    ensure!(canonicalize(dir).await? == dir, storage::STALE_RENAME);
                    name
                };
                let mut attrs = FileAttributes::empty();
                if let Some(data) = &node.payload {
                    attrs.permissions = Some(0o600);
                    let handle = session
                        .open(
                            &name,
                            OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::EXCLUDE,
                            attrs,
                        )
                        .await?
                        .handle;
                    let write = async {
                        unbound = true;
                        created.push((bind(&node.at(&stage)).await?, false));
                        unbound = false;
                        for (i, chunk) in data.bytes.chunks(32768).enumerate() {
                            session
                                .write(handle.clone(), (i * 32768) as u64, chunk.to_vec())
                                .await?;
                        }
                        if data.executable {
                            let mut access = FileAttributes::empty();
                            access.permissions = Some(data.mode());
                            session.fsetstat(handle.clone(), access).await?;
                        }
                        anyhow::Ok(())
                    }
                    .await;
                    session.close(handle).await?;
                    write?;
                } else {
                    attrs.permissions = Some(0o700);
                    session.mkdir(&name, attrs).await?;
                    unbound = true;
                    created.push((bind(&node.at(&stage)).await?, true));
                    unbound = false;
                }
            }
            ensure!(
                copy_snapshot(session, server, &stage, folder, &canonicalize).await? == nodes,
                "Copie SFTP non vérifiée"
            );
            ensure!(
                copy_snapshot(session, server, &path, folder, &canonicalize).await? == nodes,
                storage::STALE_RENAME
            );
            ensure!(
                sftp_version(&session.lstat(&from).await?.attrs, None) == sftp_version(&a, None),
                storage::STALE_RENAME
            );
            ensure!(
                canonicalize(absolute_parent).await? == absolute_parent,
                storage::STALE_RENAME
            );
            anyhow::Ok(())
        }
        .await;
        // A transport failure during the last rename gives no proof of
        // ownership of either path. Never try to remove the published name.
        let outcome = match build {
            Ok(()) => match session.rename(&created[0].0, &to).await {
                Ok(_) => {
                    *pending = None;
                    return Ok(Reply::Transferred {
                        preview: storage::entry_copy::preview(nodes),
                        path: new,
                        parent,
                        updates,
                    });
                }
                Err(SftpError::Status(s)) => Err(SftpError::Status(s).into()),
                Err(e) => return Err(e.into()),
            },
            Err(e) => Err(e),
        };
        let mut cleaned = !unbound;
        for ((name, dir), node) in created.into_iter().zip(&nodes).rev() {
            if !server.is_paired() {
                let parent = storage::parent(&name);
                let parent = if parent.is_empty() { "/" } else { parent };
                let known = async {
                    ensure!(canonicalize(parent).await? == parent, storage::STALE_RENAME);
                    if let Some(data) = &node.payload {
                        let actual =
                            read_bytes(session, &name, data.bytes.len() as u64, true).await?;
                        ensure!(data.bytes.starts_with(&actual), storage::STALE_RENAME);
                    } else {
                        ensure!(
                            session.lstat(&name).await?.attrs.is_dir(),
                            storage::STALE_RENAME
                        );
                    }
                    anyhow::Ok(())
                }
                .await;
                if known.is_err() {
                    cleaned = false;
                    break;
                }
            }
            let result = if dir {
                session.rmdir(&name).await
            } else {
                session.remove(&name).await
            };
            if result.is_err() {
                cleaned = false;
                break;
            }
        }
        if cleaned {
            *pending = None;
        }
        return outcome;
    }
    *pending = Some(to.clone());
    if let Err(e) = session.rename(&from, &to).await {
        if matches!(e, SftpError::Status(_)) {
            *pending = None;
        }
        return Err(e.into());
    }
    *pending = None;
    Ok(Reply::Transferred {
        preview: None,
        path: new,
        parent,
        updates,
    })
}

// Keep the directory and file reads on the same bounded SFTP channel.
async fn search_text(session: &RawSftpSession, path: &str) -> Result<String> {
    storage::decode(read_bytes(session, path, storage::MAX, false).await?)
}

async fn copy_snapshot(
    session: &RawSftpSession,
    server: &Remote,
    root: &str,
    folder: bool,
    canonicalize: impl AsyncFn(&str) -> Result<String>,
) -> Result<Vec<storage::entry_copy::Node>> {
    storage::entry_copy::snapshot(
        root,
        folder,
        async |path: &str| {
            ensure!(
                canonicalize(path).await? == path && session.lstat(path).await?.attrs.is_dir(),
                storage::STALE_RENAME
            );
            if server.is_paired() {
                list(session, &format!("//copy-tree{path}")).await
            } else {
                list(session, path).await
            }
        },
        async |path: &str, limit: usize| {
            ensure!(canonicalize(path).await? == path, storage::STALE_RENAME);
            let before = session.lstat(path).await?.attrs;
            let bytes = read_bytes(session, path, limit as u64, true).await?;
            let after = session.lstat(path).await?.attrs;
            ensure!(
                sftp_version(&before, None) == sftp_version(&after, None),
                storage::STALE_RENAME
            );
            Ok(storage::entry_copy::Payload {
                bytes,
                executable: before.permissions.is_some_and(|p| p & 0o100 != 0),
            })
        },
    )
    .await
}

async fn read_bytes(
    session: &RawSftpSession,
    path: &str,
    limit: u64,
    copy: bool,
) -> Result<Vec<u8>> {
    let attributes = session.lstat(path).await?.attrs;
    let size = attributes.size.context("Taille distante inconnue")?;
    ensure!(
        attributes.is_regular() && size <= limit,
        if !copy && limit == crate::raster::MAX_FILE {
            "Image non standard ou supérieure à 16 Mio"
        } else if copy {
            storage::entry_copy::TOO_LARGE
        } else {
            "Fichier non standard ou supérieur à 2 Mio"
        }
    );
    let handle = session
        .open(path, OpenFlags::READ, FileAttributes::empty())
        .await?
        .handle;
    let result = async {
        let mut bytes = Vec::with_capacity(size as usize);
        loop {
            let packet = match session
                .read(handle.clone(), bytes.len() as u64, 32768)
                .await
            {
                Ok(packet) => packet,
                Err(SftpError::Status(status))
                    if status.status_code == russh_sftp::protocol::StatusCode::Eof =>
                {
                    break;
                }
                Err(error) => return Err(error.into()),
            };
            ensure!(
                !packet.data.is_empty() && bytes.len() + packet.data.len() <= size as usize,
                "Taille du fichier modifiée"
            );
            bytes.extend_from_slice(&packet.data);
        }
        ensure!(bytes.len() == size as usize, "Lecture SFTP incomplète");
        Ok(bytes)
    }
    .await;
    session.close(handle).await?;
    result
}

async fn list(session: &RawSftpSession, path: &str) -> Result<storage::Listing> {
    let handle = session.opendir(path).await?.handle;
    let result = async {
        let mut listing = storage::Listing::default();
        loop {
            let batch = match session.readdir(handle.clone()).await {
                Ok(batch) => batch,
                Err(SftpError::Status(status))
                    if status.status_code == russh_sftp::protocol::StatusCode::Eof =>
                {
                    break;
                }
                Err(error) => return Err(error.into()),
            };
            ensure!(!batch.files.is_empty(), "Réponse SFTP vide");
            for file in batch.files {
                let name = protocol_path(file.filename).ok();
                listing.push(
                    name.as_deref(),
                    file.attrs.is_dir(),
                    file.attrs.is_regular(),
                )?;
            }
        }
        Ok(listing)
    }
    .await;
    if let Err(error) = session.close(handle).await {
        eprintln!("SFTP directory close: {error}");
    }
    result
}

async fn resolve(
    server: &Remote,
    relative_path: &str,
    operation: &Operation,
    canonicalize: impl AsyncFn(&str) -> Result<String>,
) -> Result<String> {
    protocol_path(relative_path.into())?;
    let configured = if server.root == "~" || server.root.starts_with("~/") {
        let home = canonicalize(".")
            .await
            .context("Dossier personnel distant introuvable")?;
        home_relative(&home, &server.root)
    } else {
        server.root.clone()
    };
    let root = canonicalize(&configured)
        .await
        .context("Dossier distant introuvable")?;
    ensure!(
        server.canonical_root.get_or_init(|| root.clone()) == &root,
        "Le dossier distant a changé. Rouvrez explicitement le projet."
    );
    let path = if relative_path.is_empty() {
        root.clone()
    } else {
        format!("{}/{relative_path}", root.trim_end_matches('/'))
    };
    let checked = if matches!(
        operation,
        Operation::NewFile | Operation::NewFolder | Operation::Copy(_)
    ) {
        storage::parent(&path)
    } else {
        &path
    };
    // Only the configured root may be an alias. A descendant symlink
    // can redirect writes even when its target is still inside the project.
    let checked = if checked.is_empty() { "/" } else { checked };
    ensure!(
        canonicalize(checked).await? == checked,
        "Le chemin distant a changé. Vérifiez le dossier du projet."
    );
    Ok(path)
}

async fn document_path(
    server: &Remote,
    path: String,
    operation: &Operation,
    canonicalize: impl AsyncFn(&str) -> Result<String>,
) -> Result<(String, DocumentParent)> {
    if !server.is_paired() || matches!(operation, Operation::NewFolder) {
        return Ok((path, DocumentParent::Untracked));
    }

    // Only the paired Mac resolves this namespace. Each subsequent operation
    // verifies the parent on the server, including staging and both renames.
    let bound = canonicalize(&format!("//current{path}")).await?;
    let identity = bound
        .strip_prefix("//")
        .and_then(|bound| bound.strip_suffix(&path))
        .filter(|id| id.len() == 64 && id.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .context("Dossier Ce Mac non vérifié. Relancez mac-ssh.sh.")?;
    let current = DocumentParent::Mac(identity.to_owned());
    if let Operation::Save { parent, .. } = operation {
        ensure!(
            parent == &current,
            "Le dossier du fichier a changé. Enregistrez une copie."
        );
    }
    Ok((bound, current))
}

async fn read_document(
    session: &SftpSession,
    server: &Remote,
    relative: &str,
) -> Result<storage::RemoteDocument> {
    let canonicalize = async |p: &str| protocol_path(session.canonicalize(p).await?);
    let path = resolve(server, relative, &Operation::Read, &canonicalize).await?;
    let (path, parent) = document_path(server, path, &Operation::Read, canonicalize).await?;
    let (text, attributes) = read_with_attributes(session, &path).await?;
    let read_only = attributes.permissions.context(ACCESS_ERROR)? & 0o200 == 0;
    Ok(storage::RemoteDocument {
        text,
        parent,
        read_only,
    })
}

// Authenticate once for the batch. No saved relative name is sent until the
// server has confirmed the same canonical root. Recheck it on every read.
async fn read_tabs(
    session: &SftpSession,
    server: &Remote,
    expected: &str,
    paths: &[String],
) -> Result<Reply> {
    ensure!(
        (1..=crate::ios::MAX_RESTORED_TABS).contains(&paths.len()),
        "Nombre d’onglets non valide"
    );
    for p in paths {
        ensure!(!p.is_empty(), "Nom de fichier absent");
        storage::validate(p)?;
    }
    let canonicalize = async |p: &str| protocol_path(session.canonicalize(p).await?);
    resolve(server, "", &Operation::List, &canonicalize).await?;
    ensure!(
        server.root_id().as_deref() == Some(expected),
        "Le dossier SSH a changé. Ouvrez le serveur sans reprendre les onglets."
    );
    let mut docs = Vec::with_capacity(paths.len());
    for path in paths {
        docs.push(read_document(session, server, path).await.ok());
    }
    // A disconnected transport must not be mistaken for deleted files.
    resolve(server, "", &Operation::List, &canonicalize).await?;
    Ok(Reply::Tabs(docs))
}

async fn transfer(
    session: &SftpSession,
    server: &Remote,
    relative_path: &str,
    operation: &Operation,
    pending: &mut PendingWrite,
) -> Result<Reply> {
    if let Operation::ReadTabs { root, paths } = operation {
        return read_tabs(session, server, root, paths).await;
    }
    if matches!(operation, Operation::Read) {
        let doc = read_document(session, server, relative_path).await?;
        return Ok(Reply::Document(doc.text, doc.parent, doc.read_only));
    }
    let canonicalize = async |path: &str| protocol_path(session.canonicalize(path).await?);
    let path = resolve(server, relative_path, operation, &canonicalize).await?;
    let (path, parent) = document_path(server, path, operation, canonicalize).await?;
    match operation {
        Operation::Search(_)
        | Operation::List
        | Operation::NewFile
        | Operation::NewFolder
        | Operation::InspectRename { .. }
        | Operation::Download(_)
        | Operation::TransferEntry { .. } => {
            bail!("Opération de dossier non valide")
        }
        Operation::Trash(_) => bail!("Profil Ce Mac requis"),
        Operation::Read | Operation::ReadImage | Operation::ReadTabs { .. } => {
            unreachable!("reads handled before writes")
        }
        Operation::Copy(text) | Operation::Save { text, .. } => {
            let original = if let Operation::Save { base, .. } = operation {
                let (contents, attributes) = read_with_attributes(session, &path).await?;
                ensure!(
                    &contents == base,
                    "Conflit de versions. Enregistrez une copie."
                );
                Some((base, FileAccess::from_attributes(&attributes)?))
            } else {
                None
            };
            let temporary = format!("{}/.zed-{}", storage::parent(&path), uuid::Uuid::new_v4());
            pending.staged = Some(Stage::Opening(temporary.clone()));
            let mut file = match create(session, &temporary).await {
                Ok(file) => file,
                Err(error) => {
                    if matches!(error, SftpError::Status(_)) {
                        pending.staged = None;
                    }
                    return Err(error.into());
                }
            };
            pending.staged = Some(Stage::Owned(temporary.clone()));
            if let Some((_, access)) = &original {
                access.check_private_stage(&file.metadata().await.context(ACCESS_ERROR)?)?;
            }
            file.write_all(text.as_bytes()).await?;
            file.flush().await?;
            if let Some((_, access)) = &original {
                // A new file can inherit a different group from its directory.
                // Check the open handle before granting any of the original rights.
                let current = session.symlink_metadata(&path).await?;
                ensure!(
                    FileAccess::from_attributes(&current)? == *access,
                    ACCESS_ERROR
                );
                access.check_private_stage(&file.metadata().await.context(ACCESS_ERROR)?)?;
                let mut attributes = FileAttributes::empty();
                attributes.permissions = Some(access.mode);
                file.set_metadata(attributes).await.context(ACCESS_ERROR)?;
            }
            file.shutdown().await?;
            let (staged, attributes) = read_with_attributes(session, &temporary).await?;
            ensure!(&staged == text, "Écriture incomplète");
            let Some((base, access)) = original else {
                // SFTP v3 RENAME must fail if the destination exists.
                pending.destination = Some((path.clone(), parent.clone()));
                session.rename(&temporary, &path).await?;
                return Ok(Reply::Created(parent));
            };
            ensure!(
                FileAccess::from_attributes(&attributes)? == access,
                ACCESS_ERROR
            );
            let (current, attributes) = read_with_attributes(session, &path).await?;
            ensure!(&current == base, "Fichier modifié pendant le transfert");
            ensure!(
                FileAccess::from_attributes(&attributes)? == access,
                ACCESS_ERROR
            );
            pending.destination = Some((path.clone(), parent));
            ensure!(
                session.posix_rename(&temporary, &path).await?,
                "Le serveur ne permet pas le remplacement atomique"
            );
            Ok(Reply::Saved)
        }
    }
}

#[cfg(any(target_env = "sim", test))]
#[path = "storage_sftp_tests.rs"]
pub(crate) mod regressions;
