use super::*;
use russh_sftp::protocol::{
    Attrs, Data, File, Handle, Name, SftpHandle, SftpString, Status, StatusCode,
};
use std::collections::BTreeMap;

#[derive(Default)]
struct Files {
    files: BTreeMap<Vec<u8>, Vec<u8>>,
    interrupted: bool,
    remaining: Option<usize>,
    short_read_on: Option<usize>,
    source_opens: usize,
    read_only: bool,
    staging_open: Option<StageOpen>,
    source_owner: Option<(u32, u32)>,
    staged_owner: Option<(u32, u32)>,
    staged_path: Arc<OnceLock<String>>,
    applied_mode: Arc<OnceLock<u32>>,
}

impl Files {
    fn with_source(contents: &str) -> Self {
        Self {
            files: BTreeMap::from([(b"/project/source".to_vec(), contents.as_bytes().to_vec())]),
            source_owner: Some((501, 20)),
            staged_owner: Some((501, 20)),
            ..Default::default()
        }
    }
}

enum StageOpen {
    Refuse,
    Delay,
}

impl russh_sftp::server::Handler for Files {
    type Error = StatusCode;
    fn unimplemented(&self) -> StatusCode {
        StatusCode::OpUnsupported
    }

    async fn opendir(&mut self, id: u32, path: SftpString) -> Result<Handle, StatusCode> {
        Ok(Handle {
            id,
            handle: path.as_bytes().into(),
        })
    }
    async fn readdir(&mut self, id: u32, _: SftpHandle) -> Result<Name, StatusCode> {
        if let Some(remaining) = &mut self.remaining {
            if *remaining == 0 {
                return Err(StatusCode::Eof);
            }
            let count = (*remaining).min(64);
            *remaining -= count;
            let mut files = Vec::new();
            for index in *remaining..*remaining + count {
                let mut file = File::dummy(if index == 0 {
                    ".DS_Store".to_owned()
                } else {
                    index.to_string()
                });
                file.attrs.set_regular(true);
                files.push(file);
            }
            return Ok(Name { id, files });
        }
        // Endless batches, even unsupported names must hit the bound.
        Ok(Name {
            id,
            files: (0..64).map(|_| File::dummy(".DS_Store")).collect(),
        })
    }
    async fn realpath(&mut self, id: u32, path: SftpString) -> Result<Name, StatusCode> {
        Ok(Name {
            id,
            files: vec![File::dummy(if path == "." {
                "/project".into()
            } else {
                path
            })],
        })
    }
    async fn open(
        &mut self,
        id: u32,
        path: SftpString,
        flags: OpenFlags,
        attributes: FileAttributes,
    ) -> Result<Handle, StatusCode> {
        if path == "/project/source" {
            self.source_opens += 1;
        }
        if flags.contains(OpenFlags::CREATE) {
            if !flags.contains(OpenFlags::EXCLUDE) || self.files.contains_key(path.as_bytes()) {
                return Err(StatusCode::Failure);
            }
            if matches!(self.staging_open, Some(StageOpen::Refuse)) {
                return Err(StatusCode::PermissionDenied);
            }
            if attributes.permissions != Some(0o600) {
                return Err(StatusCode::PermissionDenied);
            }
            if path.as_bytes().starts_with(b"/project/.zed-") {
                self.staged_path.get_or_init(|| path.to_string());
            }
            self.files.insert(path.as_bytes().to_vec(), Vec::new());
            if matches!(self.staging_open, Some(StageOpen::Delay)) {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
        Ok(Handle {
            id,
            handle: path.as_bytes().into(),
        })
    }
    async fn mkdir(
        &mut self,
        _: u32,
        path: SftpString,
        _: FileAttributes,
    ) -> Result<Status, StatusCode> {
        if self.files.contains_key(path.as_bytes()) {
            return Err(StatusCode::Failure);
        }
        self.files.insert(path.as_bytes().to_vec(), Vec::new());
        if path == "/project/slow-folder" {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Err(StatusCode::Ok)
    }
    async fn close(&mut self, _: u32, handle: SftpHandle) -> Result<Status, StatusCode> {
        if handle.as_bytes() == b"/project/slow-close" {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Err(StatusCode::Ok)
    }
    async fn write(
        &mut self,
        _: u32,
        handle: SftpHandle,
        _: u64,
        mut data: Vec<u8>,
    ) -> Result<Status, StatusCode> {
        if self.short_read_on == Some(2) {
            // The source grows between the two save comparisons.
            self.files
                .insert(b"/project/source".to_vec(), b"abcdef".to_vec());
        }
        let file = self
            .files
            .get_mut(handle.as_bytes())
            .ok_or(StatusCode::NoSuchFile)?;
        if !self.interrupted {
            self.interrupted = true;
            data.truncate(1);
            file.extend(data);
            return Err(StatusCode::Failure);
        }
        if data == b"delay write" {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        file.extend(data);
        Err(StatusCode::Ok)
    }
    async fn fsetstat(
        &mut self,
        _: u32,
        handle: SftpHandle,
        attributes: FileAttributes,
    ) -> Result<Status, StatusCode> {
        if !self.files.contains_key(handle.as_bytes()) {
            return Err(StatusCode::NoSuchFile);
        }
        self.applied_mode
            .set(attributes.permissions.ok_or(StatusCode::Failure)?)
            .map_err(|_| StatusCode::Failure)?;
        Err(StatusCode::Ok)
    }
    async fn fstat(&mut self, id: u32, handle: SftpHandle) -> Result<Attrs, StatusCode> {
        let path =
            String::from_utf8(handle.as_bytes().to_vec()).map_err(|_| StatusCode::Failure)?;
        self.lstat(id, path.into()).await
    }
    async fn stat(&mut self, id: u32, path: SftpString) -> Result<Attrs, StatusCode> {
        self.lstat(id, path).await
    }
    async fn lstat(&mut self, id: u32, path: SftpString) -> Result<Attrs, StatusCode> {
        let file = self
            .files
            .get(path.as_bytes())
            .ok_or(StatusCode::NoSuchFile)?;
        let mut attrs = FileAttributes::empty();
        let (owner, mode) = if path == "/project/source" {
            (
                self.source_owner,
                if self.read_only { 0o444 } else { 0o640 },
            )
        } else {
            (
                self.staged_owner,
                self.applied_mode.get().copied().unwrap_or(0o600),
            )
        };
        if let Some((uid, gid)) = owner {
            attrs.uid = Some(uid);
            attrs.gid = Some(gid);
        }
        attrs.permissions = Some(mode);
        attrs.set_regular(true);
        attrs.size = Some(file.len() as u64);
        Ok(Attrs { id, attrs })
    }
    async fn read(
        &mut self,
        id: u32,
        handle: SftpHandle,
        offset: u64,
        length: u32,
    ) -> Result<Data, StatusCode> {
        let file = self
            .files
            .get(handle.as_bytes())
            .ok_or(StatusCode::NoSuchFile)?;
        let file = if handle.as_bytes() == b"/project/source"
            && self.short_read_on == Some(self.source_opens)
        {
            file.get(..3).ok_or(StatusCode::Failure)?
        } else {
            file.as_slice()
        };
        let data = file
            .get(offset as usize..)
            .filter(|bytes| !bytes.is_empty())
            .ok_or(StatusCode::Eof)?;
        Ok(Data {
            id,
            data: data.iter().take(length as usize).copied().collect(),
        })
    }
    async fn remove(&mut self, _: u32, path: SftpString) -> Result<Status, StatusCode> {
        self.files
            .remove(path.as_bytes())
            .ok_or(StatusCode::NoSuchFile)?;
        Err(StatusCode::Ok)
    }
    async fn rename(
        &mut self,
        _: u32,
        from: SftpString,
        to: SftpString,
    ) -> Result<Status, StatusCode> {
        if self.files.contains_key(to.as_bytes()) {
            return Err(StatusCode::Failure);
        }
        let file = self
            .files
            .remove(from.as_bytes())
            .ok_or(StatusCode::NoSuchFile)?;
        self.files.insert(to.as_bytes().to_vec(), file);
        if to == "/project/code/slow" {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Err(StatusCode::Ok)
    }
}

async fn transfer(
    session: &SftpSession,
    remote: &Remote,
    path: &str,
    operation: &Operation,
) -> Result<Reply> {
    transfer_before(
        session,
        remote,
        path,
        operation,
        Instant::now() + Duration::from_secs(3),
    )
    .await
}

pub(crate) fn check() -> Result<()> {
    let malformed = [0xffu8];
    let literal = "�";
    let wire_path = |bytes: &[u8]| -> Result<SftpString> {
        let mut bytes = russh_sftp::ser::to_bytes(&bytes.to_vec())?;
        Ok(russh_sftp::de::from_bytes(&mut bytes)?)
    };
    ensure!(protocol_path(wire_path(&malformed)?).is_err());
    let decoded = protocol_path(wire_path(literal.as_bytes())?);
    ensure!(
        decoded.is_ok()
            == (std::any::TypeId::of::<SftpString>() != std::any::TypeId::of::<String>())
    );
    let (release, blocked) = std::sync::mpsc::channel();
    run_request(async {
        let (started, ready) = tokio::sync::oneshot::channel();
        let resolver = tokio::task::spawn_blocking(move || {
            if started.send(()).is_ok() {
                return blocked.recv_timeout(Duration::from_secs(2)).is_ok();
            }
            false
        });
        ready.await?;
        ensure!(timeout(Duration::from_millis(5), resolver).await.is_err());
        Ok(())
    })?;
    release.send(())?;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let (client, server) = tokio::io::duplex(65536);
            let task = tokio::spawn(russh_sftp::server::run(server, Files::default()));
            let session = SftpSession::new(client).await?;
            ensure!(home_relative("/home/user", "~/code/zed") == "/home/user/code/zed");
            ensure!(home_relative("/", "~") == "/");
            let remote:Remote = serde_json::from_value(serde_json::json!({"label":"import","host":"host","user":"test","port":22,"root":"~/code"}))?;
            let (reader,writer)=tokio::io::duplex(65536);
            let listing_task=tokio::spawn(russh_sftp::server::run(writer,Files::default()));
            let listing = RawSftpSession::new(reader);
            let deadline = || Instant::now() + Duration::from_secs(2);
            let error = directory_before(&listing,&remote,"",&Operation::List,deadline()).await.err().context("unbounded listing")?;
            ensure!(error.to_string().contains("Dossier trop volumineux"));
            listing.close_session()?;
            listing_task.abort();
            for operation in [Operation::NewFile, Operation::NewFolder, Operation::List] {
                let (reader, writer) = tokio::io::duplex(65536);
                let files = Files {remaining: Some(storage::MAX_ENTRIES), ..Default::default()};
                let handler = tokio::spawn(russh_sftp::server::run(writer, files));
                let listing = RawSftpSession::new(reader);
                let result = directory_before(&listing, &remote, "nested", &operation, deadline()).await;
                if matches!(operation, Operation::List) {
                    ensure!(matches!(result?, Reply::Entries(entries) if entries.len() == storage::MAX_ENTRIES - 1));
                } else {
                    ensure!(result.err().context("overflow accepted")?.to_string().contains("Limite de"));
                }
                listing.close_session()?;
                handler.abort();
            }
            let copy = Operation::Copy("contents".into());
            ensure!(transfer(&session, &remote, "file", &copy).await.is_err());
            ensure!(!session.try_exists("/project/code/file").await?);
            ensure!(matches!(
                transfer(&session, &remote, "file", &copy).await?,
                Reply::Created(DocumentParent::Untracked)
            ));
            ensure!(
                transfer(&session, &remote, "file", &Operation::Copy("other".into()))
                    .await
                    .is_err()
            );
            ensure!(read(&session, "/project/code/file").await? == "contents");
            let deadline = || Instant::now() + Duration::from_millis(50);
            let error = transfer_before(&session,&remote,"cancel",&Operation::Copy("delay write".into()),deadline())
                .await.err().context("unexpected write")?;
            ensure!(error.to_string() == "Délai SSH dépassé");
            ensure!(!session.try_exists("/project/code/cancel").await?);
            let result = transfer_before(&session,&remote,"slow",&copy,deadline()).await;
            ensure!(matches!(finish(result, std::future::pending()).await?,Reply::Created(DocumentParent::Untracked)));
            check_delayed_creates().await?;
            check_staging_open().await?;
            check_save_access().await?;
            check_short_reads().await?;
            check_descendants().await?;
            let mut alias = remote.clone();
            let mut file = create(&session,"/other/file").await?;
            file.write_all(b"contents").await?;
            file.shutdown().await?;
            alias.root = "/other".into();
            let operation = Operation::Save {parent:DocumentParent::Untracked,base:"contents".into(),text:"edit".into()};
            let error = transfer(&session,&alias,"file",&operation).await.err().context("alias changed")?;
            ensure!(error.to_string().contains("dossier distant a changé"));
            let storage::Project::Server(reopened) = storage::Project::Server(alias).for_open() else {anyhow::bail!("server missing")};
            ensure!(reopened.canonical_root.get().is_none());
            ensure!(remote.canonical_root.get().is_some());
            session.close().await?;
            task.abort();
            Ok(())
        })
}

pub(crate) fn check_paired(original: &Remote, renewed: &Remote) -> Result<()> {
    run_request(async {
        let path = "/src/config";
        let lookup =
            async |path: &str| Ok(path.replace("//current", &format!("//{}", "a".repeat(64))));
        let replaced =
            async |path: &str| Ok(path.replace("//current", &format!("//{}", "b".repeat(64))));
        for operation in [
            Operation::Read,
            Operation::NewFile,
            Operation::Copy("template".into()),
        ] {
            let (bound, parent) = document_path(original, path.into(), &operation, lookup).await?;
            ensure!(bound == format!("//{}{path}", "a".repeat(64)));
            let save = Operation::Save {
                parent,
                base: "template".into(),
                text: "edited".into(),
            };
            ensure!(document_path(renewed, path.into(), &save, lookup).await?.0 == bound);
            let (_, reopened) =
                document_path(renewed, path.into(), &Operation::Read, replaced).await?;
            ensure!(
                document_path(renewed, path.into(), &save, replaced)
                    .await
                    .is_err()
            );
            let save = Operation::Save {
                parent: reopened,
                base: "template".into(),
                text: "edited".into(),
            };
            document_path(renewed, path.into(), &save, replaced).await?;
        }
        for invalid in [path.to_string(), format!("//{}/src/other", "a".repeat(64))] {
            ensure!(
                document_path(original, path.into(), &Operation::Read, async |_: &str| Ok(
                    invalid.clone()
                ))
                .await
                .is_err()
            );
        }
        Ok(())
    })
}

async fn check_descendants() -> Result<()> {
    let remote = Remote::parse("test@host/alias")?;
    let canonicalize = async |path: &str| Ok(path.replace("/alias", "/work"));
    ensure!(
        resolve(&remote, "src/config", &Operation::Read, canonicalize).await? == "/work/src/config"
    );
    for operation in [
        Operation::List,
        Operation::Read,
        Operation::NewFile,
        Operation::NewFolder,
        Operation::Copy("draft".into()),
        Operation::Save {
            parent: DocumentParent::Untracked,
            base: "template".into(),
            text: "edit".into(),
        },
    ] {
        let redirected = async |path: &str| {
            Ok(path
                .replace("/alias", "/work")
                .replace("/work/src", "/work/other"))
        };
        let result = resolve(&remote, "src/config", &operation, redirected).await;
        ensure!(result.is_err());
    }
    Ok(())
}

async fn check_save_access() -> Result<()> {
    let remote = Remote::parse("test@host")?;
    let save = Operation::Save {
        parent: DocumentParent::Untracked,
        base: "original".into(),
        text: "edited".into(),
    };
    let files = Files {
        interrupted: true,
        read_only: true,
        ..Files::with_source("original")
    };
    let staged = files.staged_path.clone();
    let (client, server) = tokio::io::duplex(65536);
    let task = tokio::spawn(russh_sftp::server::run(server, files));
    let session = SftpSession::new(client).await?;
    ensure!(
        matches!(transfer(&session, &remote, "source", &Operation::Read).await?,
        Reply::Document(text, _, true) if text == "original")
    );
    let error = transfer(&session, &remote, "source", &save)
        .await
        .err()
        .context("read-only save")?;
    ensure!(error.to_string() == storage::READ_ONLY && staged.get().is_none());
    transfer(&session, &remote, "copy", &Operation::Copy("edited".into())).await?;
    ensure!(read(&session, "/project/copy").await? == "edited");
    ensure!(read(&session, "/project/source").await? == "original");
    session.close().await?;
    task.abort();

    let owner = Some((501, 20));
    for (source_owner, staged_owner) in [
        (owner, Some((501, 80))),
        (owner, Some((502, 20))),
        (owner, None),
        (None, None),
        (owner, owner),
    ] {
        let files = Files {
            interrupted: true,
            source_owner,
            staged_owner,
            ..Files::with_source("original")
        };
        let applied = files.applied_mode.clone();
        let staged = files.staged_path.clone();
        let (client, server) = tokio::io::duplex(65536);
        let task = tokio::spawn(russh_sftp::server::run(server, files));
        let session = SftpSession::new(client).await?;
        let error = transfer(&session, &remote, "source", &save)
            .await
            .err()
            .context("unexpected replacement")?;
        if source_owner == owner && staged_owner == owner {
            // This fixture does not advertise POSIX rename.
            ensure!(error.to_string().contains("remplacement atomique"));
            ensure!(applied.get() == Some(&0o640));
        } else {
            ensure!(error.to_string() == ACCESS_ERROR);
            ensure!(applied.get().is_none());
        }
        if let Some(path) = staged.get() {
            ensure!(!session.try_exists(path).await?);
        }
        ensure!(read(&session, "/project/source").await? == "original");
        session.close().await?;
        task.abort();
    }
    Ok(())
}

async fn check_short_reads() -> Result<()> {
    let save = Operation::Save {
        parent: DocumentParent::Untracked,
        base: "abc".into(),
        text: "edited".into(),
    };
    let remote = Remote::parse("test@host")?;
    for (operation, short_read) in [(&Operation::Read, 1), (&save, 1), (&save, 2)] {
        let (client, server) = tokio::io::duplex(65536);
        let source = if short_read == 1 { "abcdef" } else { "abc" };
        let files = Files {
            interrupted: true,
            short_read_on: Some(short_read),
            ..Files::with_source(source)
        };
        let task = tokio::spawn(russh_sftp::server::run(server, files));
        let session = SftpSession::new(client).await?;
        let error = transfer(&session, &remote, "source", operation)
            .await
            .err()
            .context("accepted short read")?;
        ensure!(error.to_string().contains("Lecture SFTP incomplète"));
        ensure!(read(&session, "/project/source").await? == "abcdef");
        session.close().await?;
        task.abort();
    }
    Ok(())
}

async fn check_staging_open() -> Result<()> {
    let remote = Remote::parse("test@host")?;
    let save = Operation::Save {
        parent: DocumentParent::Untracked,
        base: "original".into(),
        text: "edited".into(),
    };
    for response in [StageOpen::Delay, StageOpen::Refuse] {
        let delayed = matches!(response, StageOpen::Delay);
        let (client, server) = tokio::io::duplex(65536);
        let files = Files {
            staging_open: Some(response),
            ..Files::with_source("original")
        };
        let task = tokio::spawn(russh_sftp::server::run(server, files));
        let session = SftpSession::new(client).await?;
        let deadline = Instant::now() + Duration::from_millis(50);
        let error = transfer_before(&session, &remote, "source", &save, deadline)
            .await
            .err()
            .context("unexpected staging acknowledgement")?;
        let notice = error.to_string();
        if delayed {
            let path = notice
                .strip_prefix("Création temporaire incertaine. Vérifiez sur le serveur : ")
                .context("missing staging path")?;
            ensure!(path.starts_with("/project/.zed-") && session.try_exists(path).await?);
        } else {
            ensure!(
                matches!(error.downcast_ref::<SftpError>(), Some(SftpError::Status(status)) if status.status_code == StatusCode::PermissionDenied)
            );
            ensure!(!notice.contains("incertaine"));
        }
        ensure!(read(&session, "/project/source").await? == "original");
        session.close().await?;
        task.abort();
    }
    Ok(())
}

async fn check_delayed_creates() -> Result<()> {
    let remote = Remote::parse("test@host")?;
    for (name, operation) in [
        ("slow-close", Operation::NewFile),
        ("slow-folder", Operation::NewFolder),
    ] {
        let (client, server) = tokio::io::duplex(65536);
        let files = Files {
            remaining: Some(0),
            ..Default::default()
        };
        let task = tokio::spawn(russh_sftp::server::run(server, files));
        let session = RawSftpSession::new(client);
        let deadline = Instant::now() + Duration::from_millis(50);
        let error = directory_before(&session, &remote, name, &operation, deadline)
            .await
            .err()
            .context("unexpected creation acknowledgement")?;
        ensure!(error.to_string().contains("Une entrée existe"));
        ensure!(error.to_string().contains("Actualisez"));
        session.lstat(format!("/project/{name}")).await?;
        session.close_session()?;
        task.abort();
    }
    Ok(())
}
