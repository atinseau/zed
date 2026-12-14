use super::{
    DirectoryIdentity, DocumentParent, Listing, LocalProject, MAX, Operation, Reply, decode, leaf,
    parent,
};
use anyhow::{Context, Result, ensure};
use std::{
    ffi::{CStr, CString, c_char, c_int, c_void},
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    os::{
        darwin::fs::MetadataExt as _,
        fd::{AsRawFd, FromRawFd, IntoRawFd},
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::Path,
};
use uuid::Uuid;

// Darwin's *at calls keep every operation relative to a pinned directory.
// O_NOFOLLOW_ANY rejects symlinks even in intermediate path components.
const O_NONBLOCK: c_int = 0x4;
const O_NOFOLLOW: c_int = 0x100;
const O_CREAT: c_int = 0x200;
const O_EXCL: c_int = 0x800;
const O_DIRECTORY: c_int = 0x100000;
const O_CLOEXEC: c_int = 0x1000000;
const O_NOFOLLOW_ANY: c_int = 0x20000000;
const O_WRONLY: c_int = 1;
const UF_TRACKED: u32 = 0x40;

#[repr(C)]
struct DirectoryEntry {
    inode: u64,
    offset: u64,
    length: u16,
    name_length: u16,
    kind: u8,
    name: [c_char; 1024],
}

unsafe extern "C" {
    #[cfg(any(target_env = "sim", test))]
    fn fchflags(fd: c_int, flags: u32) -> c_int;
    fn openat(directory: c_int, path: *const c_char, flags: c_int, ...) -> c_int;
    fn mkdirat(directory: c_int, name: *const c_char, mode: u16) -> c_int;
    fn unlinkat(directory: c_int, name: *const c_char, flags: c_int) -> c_int;
    fn renameatx_np(
        source: c_int,
        from: *const c_char,
        destination: c_int,
        to: *const c_char,
        flags: u32,
    ) -> c_int;
    fn fdopendir(directory: c_int) -> *mut c_void;
    fn readdir(stream: *mut c_void) -> *const DirectoryEntry;
    fn closedir(stream: *mut c_void) -> c_int;
    fn __error() -> *mut c_int;
    fn acl_get_fd_np(fd: c_int, kind: c_int) -> *mut c_void;
    fn acl_free(acl: *mut c_void) -> c_int;
    fn flistxattr(fd: c_int, names: *mut u8, size: usize, options: c_int) -> isize;
    fn fgetxattr(
        fd: c_int,
        name: *const c_char,
        value: *mut u8,
        size: usize,
        position: u32,
        options: c_int,
    ) -> isize;
    fn fsetxattr(
        fd: c_int,
        name: *const c_char,
        value: *const u8,
        size: usize,
        position: u32,
        options: c_int,
    ) -> c_int;
}

pub(super) fn check(status: c_int) -> io::Result<()> {
    if status < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

pub(super) fn preserve_permissions(file: &File, original: &std::fs::Metadata) -> Result<()> {
    let staged = file.metadata()?;
    ensure!(
        staged.uid() == original.uid() && staged.gid() == original.gid(),
        "Propriétaire ou groupe différent. Enregistrez une copie."
    );
    file.set_permissions(original.permissions())?;
    Ok(())
}

const METADATA_ERROR: &str = "Métadonnées non conservées. Utilisez Enregistrer sous…";

fn read_metadata(limit: usize, read: impl Fn(*mut u8, usize) -> isize) -> Result<Vec<u8>> {
    let size = read(std::ptr::null_mut(), 0);
    ensure!(size >= 0 && size as usize <= limit, METADATA_ERROR);
    let mut bytes = vec![0; size as usize];
    ensure!(
        read(bytes.as_mut_ptr(), bytes.len()) == size,
        METADATA_ERROR
    );
    Ok(bytes)
}

fn attribute(file: &File, name: &CStr, limit: usize) -> Result<Vec<u8>> {
    read_metadata(limit, |buffer, size| unsafe {
        fgetxattr(file.as_raw_fd(), name.as_ptr(), buffer, size, 0, 0)
    })
}

fn preserve_attributes(original: &File, stage: &File) -> Result<()> {
    // An ACL on either descriptor can change effective access after replacement.
    const ACL_TYPE_EXTENDED: c_int = 0x100;
    for file in [original, stage] {
        let acl = unsafe { acl_get_fd_np(file.as_raw_fd(), ACL_TYPE_EXTENDED) };
        if !acl.is_null() {
            check(unsafe { acl_free(acl) }).context(METADATA_ERROR)?;
            anyhow::bail!(METADATA_ERROR);
        }
        ensure!(
            io::Error::last_os_error().kind() == io::ErrorKind::NotFound,
            METADATA_ERROR
        );
    }

    let mut remaining = MAX as usize;
    let names = read_metadata(remaining, |buffer, size| unsafe {
        flistxattr(original.as_raw_fd(), buffer, size, 0)
    })?;
    for name in names.split_inclusive(|byte| *byte == 0) {
        let name = CStr::from_bytes_with_nul(name).context(METADATA_ERROR)?;
        let value = attribute(original, name, remaining)?;
        remaining -= value.len();
        // Darwin may assign protected attributes to the new file itself.
        if attribute(stage, name, value.len()).is_ok_and(|existing| existing == value) {
            continue;
        }
        check(unsafe {
            fsetxattr(
                stage.as_raw_fd(),
                name.as_ptr(),
                value.as_ptr(),
                value.len(),
                0,
                0,
            )
        })
        .context(METADATA_ERROR)?;
        ensure!(
            attribute(stage, name, value.len())? == value,
            METADATA_ERROR
        );
    }
    Ok(())
}

pub(super) struct Directory(File);

impl Directory {
    pub(super) fn open(path: &Path) -> Result<Self> {
        Ok(Self(
            OpenOptions::new()
                .read(true)
                .custom_flags(O_DIRECTORY | O_NOFOLLOW)
                .open(path)?,
        ))
    }

    fn open_at(&self, path: &CStr, flags: c_int) -> Result<File> {
        let descriptor = unsafe {
            openat(
                self.0.as_raw_fd(),
                path.as_ptr(),
                flags | O_CLOEXEC | O_NOFOLLOW_ANY | O_NONBLOCK,
                0o600 as c_int,
            )
        };
        check(descriptor)?;
        // openat returned a new descriptor owned by this caller.
        Ok(unsafe { File::from_raw_fd(descriptor) })
    }

    fn identity(&self) -> Result<DirectoryIdentity> {
        let metadata = self.0.metadata()?;
        Ok((metadata.dev(), metadata.ino()))
    }

    fn directory(&self, path: &str) -> Result<Self> {
        Ok(Self(self.open_at(&CString::new(path)?, O_DIRECTORY)?))
    }

    fn document(&self, name: &CStr) -> Result<File> {
        let file = self.open_at(name, 0)?;
        let metadata = file.metadata()?;
        ensure!(
            metadata.is_file() && metadata.nlink() == 1,
            "Fichier non standard ou lié"
        );
        Ok(file)
    }

    fn read(&self, name: &CStr) -> Result<(String, bool)> {
        let mut bytes = Vec::new();
        let file = self.document(name)?;
        let read_only = file.metadata()?.mode() & 0o200 == 0;
        file.take(MAX + 1).read_to_end(&mut bytes)?;
        Ok((decode(bytes)?, read_only))
    }

    fn create(&self, name: &CStr) -> Result<File> {
        self.open_at(name, O_CREAT | O_EXCL | O_WRONLY)
    }

    pub(super) fn install_project(&self, staging: &Path, name: &str) -> Result<()> {
        self.directory(".")?.list()?.require_space()?;
        let source = Self::open(staging)?;
        let project = source.directory("project")?;
        project.list()?;
        let name = CString::new(name)?;
        const RENAME_EXCL: u32 = 4;
        // The destination may have appeared while Git was downloading.
        // Never merge or replace another project's contents.
        check(unsafe {
            renameatx_np(
                source.0.as_raw_fd(),
                c"project".as_ptr(),
                self.0.as_raw_fd(),
                name.as_ptr(),
                RENAME_EXCL,
            )
        })
        .context("Installation impossible. Vérifiez le nom du projet et l’espace disponible")
    }

    pub(super) fn create_folder(&self, name: &str) -> Result<()> {
        self.directory(".")?.list()?.require_space()?;
        let name = CString::new(name)?;
        Ok(check(unsafe {
            mkdirat(self.0.as_raw_fd(), name.as_ptr(), 0o700)
        })?)
    }

    pub(super) fn list(self) -> Result<Listing> {
        let stream = unsafe { fdopendir(self.0.as_raw_fd()) };
        ensure!(!stream.is_null(), "Lecture du dossier impossible");
        // fdopendir takes ownership only on success.
        let _descriptor = self.0.into_raw_fd();
        let mut entries = super::Listing::default();
        loop {
            let item = unsafe {
                *__error() = 0;
                readdir(stream)
            };
            if item.is_null() {
                let error = io::Error::last_os_error();
                check(unsafe { closedir(stream) })?;
                if error.raw_os_error() != Some(0) {
                    return Err(error.into());
                }
                return Ok(entries);
            }
            // Darwin dirent records are variable-length and valid until the next call.
            let (kind, name) = unsafe {
                (
                    (*item).kind,
                    CStr::from_ptr((&raw const (*item).name).cast()),
                )
            };
            const DT_DIR: u8 = 4;
            const DT_REG: u8 = 8;
            if let Err(error) = entries.push(name.to_str().ok(), kind == DT_DIR, kind == DT_REG) {
                check(unsafe { closedir(stream) })?;
                return Err(error);
            }
        }
    }

    fn publish(
        &self,
        name: &CStr,
        base: Option<&str>,
        text: &str,
        staged: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        if let Some(base) = base {
            let (contents, read_only) = self.read(name)?;
            ensure!(!read_only, super::READ_ONLY);
            ensure!(
                contents == base,
                "Conflit de versions. Enregistrez une copie."
            );
        }
        let temporary = CString::new(format!(".zed-{}", Uuid::new_v4()))?;
        let mut file = self.create(&temporary)?;
        let descriptor = self.0.as_raw_fd();
        let result = (|| {
            file.write_all(text.as_bytes())?;
            file.sync_all()?;
            staged()?;
            ensure!(self.read(&temporary)?.0 == text, "Écriture incomplète");
            let Some(base) = base else {
                const RENAME_EXCL: u32 = 4;
                ensure!(
                    self.document(&temporary)?.metadata()?.ino() == file.metadata()?.ino(),
                    "Copie temporaire modifiée"
                );
                check(unsafe {
                    renameatx_np(
                        descriptor,
                        temporary.as_ptr(),
                        descriptor,
                        name.as_ptr(),
                        RENAME_EXCL,
                    )
                })?;
                return Ok(());
            };
            super::coordinator::replace(&self.0, name, || {
                let current = self.document(name)?;
                let metadata = current.metadata()?;
                ensure!(metadata.mode() & 0o200 != 0, super::READ_ONLY);
                let mut bytes = Vec::new();
                (&current).take(MAX + 1).read_to_end(&mut bytes)?;
                ensure!(
                    bytes == base.as_bytes(),
                    "Conflit de versions. Enregistrez une copie."
                );
                // Files can request a document ID. Darwin carries it across the
                // atomic replacement, unlike arbitrary file flags.
                ensure!(
                    metadata.mode() & 0o7000 == 0 && metadata.st_flags() & !UF_TRACKED == 0,
                    METADATA_ERROR
                );
                let staged = file.metadata()?;
                ensure!(
                    staged.nlink() == 1
                        && staged.mode() & 0o077 == 0
                        && staged.uid() == metadata.uid()
                        && staged.gid() == metadata.gid(),
                    METADATA_ERROR
                );
                preserve_attributes(&current, &file)?;
                preserve_permissions(&file, &metadata)?;
                let published = self.document(&temporary)?.metadata()?;
                ensure!(
                    published.ino() == staged.ino() && published.mode() == metadata.mode(),
                    "Copie temporaire modifiée. Utilisez Enregistrer sous…"
                );
                let latest = self.document(name)?.metadata()?;
                ensure!(
                    latest.ino() == metadata.ino()
                        && latest.ctime() == metadata.ctime()
                        && latest.ctime_nsec() == metadata.ctime_nsec(),
                    "Fichier remplacé pendant l’enregistrement"
                );
                check(unsafe {
                    renameatx_np(descriptor, temporary.as_ptr(), descriptor, name.as_ptr(), 0)
                })?;
                Ok(())
            })
        })();
        if result.is_err()
            && let Err(error) = check(unsafe { unlinkat(descriptor, temporary.as_ptr(), 0) })
        {
            eprintln!("Temporary file: {error}");
        }
        result
    }

    fn snapshot(&self, name: &str, folder: bool) -> Result<Vec<super::entry_copy::Node>> {
        use super::entry_copy::{Payload, TOO_LARGE, snapshot};
        futures::executor::block_on(snapshot(
            name,
            folder,
            async |path: &str| self.directory(path)?.list(),
            async |path: &str, limit: usize| {
                let file = self.document(&CString::new(path)?)?;
                let before = file.metadata()?;
                ensure!(before.len() <= limit as u64, TOO_LARGE);
                let mut bytes = Vec::with_capacity(before.len() as usize);
                (&file).take(limit as u64 + 1).read_to_end(&mut bytes)?;
                let after = file.metadata()?;
                ensure!(
                    before.len() == bytes.len() as u64
                        && before.ctime() == after.ctime()
                        && before.ctime_nsec() == after.ctime_nsec(),
                    super::STALE_RENAME
                );
                Ok(Payload {
                    bytes,
                    executable: before.mode() & 0o100 != 0,
                })
            },
        ))
    }

    fn duplicate(
        &self,
        source: &str,
        folder: bool,
        output: &Self,
        target: &str,
        recheck: impl Fn() -> Result<()>,
    ) -> Result<Option<String>> {
        let nodes = self.snapshot(source, folder)?;
        output.install_snapshot(target, folder, &nodes, recheck, || {
            ensure!(self.snapshot(source, folder)? == nodes, super::STALE_RENAME);
            Ok(())
        })?;
        Ok(super::entry_copy::preview(nodes))
    }

    fn install_snapshot(
        &self,
        target: &str,
        folder: bool,
        nodes: &[super::entry_copy::Node],
        recheck: impl Fn() -> Result<()>,
        verify_source: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        ensure!(
            super::valid(target)
                && nodes.first().is_some_and(
                    |node| node.relative.is_empty() && node.payload.is_none() == folder
                ),
            "Destination invalide"
        );
        let output = self;
        let stage = format!(".zed-{}", Uuid::new_v4());
        let target = CString::new(target)?;
        let fd = output.0.as_raw_fd();
        let mut created = Vec::new();
        let result = (|| -> Result<()> {
            for node in nodes {
                super::validate(&node.relative)?;
                let name = CString::new(node.at(&stage))?;
                if let Some(data) = &node.payload {
                    let mut file = output.create(&name)?;
                    created.push((name, false, file.metadata()?.ino()));
                    file.write_all(&data.bytes)?;
                    file.set_permissions(std::fs::Permissions::from_mode(data.mode()))?;
                    file.sync_all()?;
                } else {
                    let path = name.to_str()?;
                    let child = CString::new(leaf(path))?;
                    let directory = if parent(path).is_empty() {
                        None
                    } else {
                        Some(output.directory(parent(path))?)
                    };
                    let parent_fd = directory.as_ref().map_or(fd, |d| d.0.as_raw_fd());
                    check(unsafe { mkdirat(parent_fd, child.as_ptr(), 0o700) })?;
                    let id = output.directory(path)?.identity()?;
                    created.push((name, true, id.1));
                }
            }
            ensure!(
                output.snapshot(&stage, folder)? == nodes,
                "Copie locale non vérifiée"
            );
            recheck()?;
            verify_source()?;
            let name = CString::new(stage.as_str())?;
            super::coordinator::replace(&output.0, &target, || {
                recheck()?;
                const RENAME_EXCL: u32 = 4;
                ensure!(
                    output
                        .open_at(&name, if folder { O_DIRECTORY } else { 0 })?
                        .metadata()?
                        .ino()
                        == created[0].2,
                    "Copie temporaire remplacée"
                );
                if let Err(e) = check(unsafe {
                    renameatx_np(fd, name.as_ptr(), fd, target.as_ptr(), RENAME_EXCL)
                }) {
                    ensure!(e.kind() != io::ErrorKind::AlreadyExists, super::NAME_TAKEN);
                    return Err(e.into());
                }
                Ok(())
            })
        })();
        if result.is_err() {
            // Never recurse into an unexpected entry or unlink a replaced path.
            for (name, directory, inode) in created.into_iter().rev() {
                let cleanup = (|| -> Result<()> {
                    let path = name.to_str()?;
                    let parent = if parent(path).is_empty() {
                        None
                    } else {
                        Some(output.directory(parent(path))?)
                    };
                    let owner = parent.as_ref().unwrap_or(output);
                    let leaf = CString::new(leaf(path))?;
                    let opened = owner.open_at(&leaf, if directory { O_DIRECTORY } else { 0 })?;
                    ensure!(opened.metadata()?.ino() == inode, super::STALE_RENAME);
                    const AT_REMOVEDIR: c_int = 0x80;
                    check(unsafe {
                        unlinkat(
                            owner.0.as_raw_fd(),
                            leaf.as_ptr(),
                            if directory { AT_REMOVEDIR } else { 0 },
                        )
                    })?;
                    Ok(())
                })();
                if cleanup.is_err() {
                    return result.with_context(|| format!("Vérifiez la copie temporaire {stage}"));
                }
            }
        }
        result
    }

    fn trash(&self, request: &super::TrashRequest) -> Result<Reply> {
        use super::{TrashItem, TrashRequest};
        use std::os::unix::fs::DirBuilderExt;
        let (dev, ino) = self.identity()?;
        let birth = self
            .0
            .metadata()?
            .created()?
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        let base = super::data()
            .join("Trash")
            .join(format!("{dev}-{ino}-{birth}"));
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&base)?;
        let vault = Self::open(&base)?;
        let read = |slot: &Self| -> Result<TrashItem> {
            let mut data = Vec::new();
            slot.document(c"record")?
                .take(16385)
                .read_to_end(&mut data)?;
            ensure!(data.len() <= 16384, super::STALE_RENAME);
            let record: TrashItem = serde_json::from_slice(&data)?;
            record.validate()?;
            Ok(record)
        };
        let item = match request {
            TrashRequest::List => {
                let mut items = Vec::new();
                for entry in std::fs::read_dir(&base)? {
                    let key = entry?.file_name().to_string_lossy().to_string();
                    if Uuid::parse_str(&key).is_err() {
                        continue;
                    }
                    let slot = vault.directory(&key)?;
                    match slot.open_at(c"item", 0) {
                        Err(e)
                            if e.downcast_ref::<io::Error>()
                                .is_some_and(|e| e.kind() == io::ErrorKind::NotFound) =>
                        {
                            continue;
                        }
                        opened => {
                            opened?;
                        }
                    }
                    let record = read(&slot)?;
                    ensure!(record.id == key, super::STALE_RENAME);
                    items.push(record);
                }
                return Ok(Reply::Trash(items));
            }
            TrashRequest::Put(i) | TrashRequest::Restore(i) => i,
        };
        let output = if parent(&item.path).is_empty() {
            Self(self.0.try_clone()?)
        } else {
            self.directory(parent(&item.path))?
        };
        ensure!(
            format!("{:?}", output.identity()?) == item.parent,
            super::STALE_RENAME
        );
        let key = CString::new(item.id.as_str())?;
        let name = CString::new(leaf(&item.path))?;
        let restore = matches!(request, TrashRequest::Restore(_));
        if !restore {
            check(unsafe { mkdirat(vault.0.as_raw_fd(), key.as_ptr(), 0o700) })?;
        }
        let slot = vault.directory(&item.id)?;
        let (source, old, target, new): (&Self, &CStr, &Self, &CStr) = if restore {
            ensure!(read(&slot)? == *item, super::STALE_RENAME);
            output.directory(".")?.list()?.require_space()?;
            (&slot, c"item", &output, &name)
        } else {
            let bytes = serde_json::to_vec(item)?;
            ensure!(bytes.len() <= 16384, "Chemin trop long");
            let mut record = slot.create(c"record")?;
            record.write_all(&bytes)?;
            record.sync_all()?;
            (&output, &name, &slot, c"item")
        };
        super::coordinator::replace(&output.0, &name, || {
            let file = if item.folder {
                source.open_at(old, O_DIRECTORY)?
            } else {
                source.document(old)?
            };
            let m = file.metadata()?;
            let actual = super::RenameSource {
                path: item.path.clone(),
                parent: DocumentParent::Local(output.identity()?),
                folder: item.folder,
                version: super::EntryVersion::Local((m.dev(), m.ino()), m.created()?),
            };
            ensure!(
                TrashItem::from_source(&actual)?.entry == item.entry,
                super::STALE_RENAME
            );
            if let Err(e) = check(unsafe {
                renameatx_np(
                    source.0.as_raw_fd(),
                    old.as_ptr(),
                    target.0.as_raw_fd(),
                    new.as_ptr(),
                    4,
                )
            }) {
                ensure!(
                    e.kind() != io::ErrorKind::AlreadyExists,
                    "Ce nom existe déjà. Déplacez le fichier homonyme avant de restaurer."
                );
                return Err(e.into());
            }
            Ok(())
        })?;
        if restore {
            // Only metadata is disposable. Never recursively remove a slot.
            unsafe {
                unlinkat(slot.0.as_raw_fd(), c"record".as_ptr(), 0);
                unlinkat(vault.0.as_raw_fd(), key.as_ptr(), 0x80);
            }
        }
        Ok(Reply::Trash(Vec::new()))
    }

    pub(super) fn perform(
        &self,
        project: &LocalProject,
        path: &str,
        operation: &Operation,
    ) -> Result<Reply> {
        let directory = self
            .directory(&project.name)
            .context("Projet inaccessible")?;
        let identity = directory.identity()?;
        ensure!(
            project.identity.get_or_init(|| identity) == &identity,
            "Le dossier local a changé. Rouvrez explicitement le projet."
        );
        if let Operation::Trash(request) = operation {
            return directory.trash(request);
        }
        if let Operation::Search(plan) = operation {
            return futures::executor::block_on(plan.run(
                async |path: &str| {
                    let Reply::Entries(entries) = self.perform(project, path, &Operation::List)?
                    else {
                        anyhow::bail!("Dossier inaccessible")
                    };
                    Ok(entries)
                },
                async |path: &str| {
                    let Reply::Document(text, ..) =
                        self.perform(project, path, &Operation::Read)?
                    else {
                        anyhow::bail!("Fichier inaccessible")
                    };
                    Ok(text)
                },
            ))
            .map(Reply::Matches);
        }
        if path.is_empty() {
            ensure!(matches!(operation, Operation::List), "Nom manquant");
            return Ok(Reply::Entries(directory.list()?.finish()));
        }
        let destination = if let Operation::TransferEntry { target, .. } = operation
            && parent(&target.path) != parent(path)
        {
            Some(if parent(&target.path).is_empty() {
                Self(directory.0.try_clone()?)
            } else {
                directory
                    .directory(parent(&target.path))
                    .context("Dossier de destination inaccessible")?
            })
        } else {
            None
        };
        let (directory, parent_identity) = if parent(path).is_empty() {
            (directory, identity)
        } else {
            let parent = directory.directory(parent(path))?;
            let parent_identity = parent.identity()?;
            (parent, parent_identity)
        };
        let name = CString::new(leaf(path))?;
        let current = DocumentParent::Local(parent_identity);
        match operation {
            Operation::InspectRename { .. } | Operation::TransferEntry { .. } => {
                let folder = match operation {
                    Operation::InspectRename { folder } => *folder,
                    Operation::TransferEntry { source, .. } => source.folder,
                    _ => unreachable!(),
                };
                let inspect = || -> Result<_> {
                    let item = if folder {
                        directory.open_at(&name, O_DIRECTORY)?
                    } else {
                        directory.document(&name)?
                    };
                    let m = item.metadata()?;
                    Ok(super::RenameSource {
                        path: path.to_owned(),
                        folder,
                        parent: current.clone(),
                        version: super::EntryVersion::Local((m.dev(), m.ino()), m.created()?),
                    })
                };
                if let Operation::TransferEntry { source, target } = operation {
                    let output = destination.as_ref().unwrap_or(&directory);
                    let parent = DocumentParent::Local(output.identity()?);
                    target.check_parent(source, &parent)?;
                    let entries = if destination.is_some() || target.paste.is_some() {
                        Some(Self(output.0.try_clone()?).list()?)
                    } else {
                        None
                    };
                    let path = target.choose(source, entries)?;
                    if target.duplicate {
                        ensure!(inspect()? == **source, super::STALE_RENAME);
                        let preview = directory.duplicate(
                            leaf(&source.path),
                            folder,
                            output,
                            leaf(&path),
                            || {
                                ensure!(inspect()? == **source, super::STALE_RENAME);
                                Ok(())
                            },
                        )?;
                        return Ok(Reply::Transferred {
                            preview,
                            path,
                            parent,
                            updates: Vec::new(),
                        });
                    }
                    let target = CString::new(leaf(&path))?;
                    let fd = directory.0.as_raw_fd();
                    // Recheck the selected object inside the coordinated write.
                    // RENAME_EXCL closes the final destination existence race.
                    super::coordinator::replace(&directory.0, &name, || {
                        ensure!(inspect()? == **source, super::STALE_RENAME);
                        const RENAME_EXCL: u32 = 4;
                        if let Err(e) = check(unsafe {
                            renameatx_np(
                                fd,
                                name.as_ptr(),
                                output.0.as_raw_fd(),
                                target.as_ptr(),
                                RENAME_EXCL,
                            )
                        }) {
                            ensure!(e.kind() != io::ErrorKind::AlreadyExists, super::NAME_TAKEN);
                            return Err(e.into());
                        }
                        Ok(())
                    })?;
                    Ok(Reply::Transferred {
                        preview: None,
                        path,
                        parent,
                        updates: Vec::new(),
                    })
                } else {
                    Ok(Reply::Inspected(std::sync::Arc::new(inspect()?)))
                }
            }
            Operation::Download(_) => anyhow::bail!("Sélectionnez un dossier distant"),
            Operation::ReadTabs { .. } => anyhow::bail!("Reprise SSH sur un projet local"),
            Operation::Trash(_) | Operation::Search(_) => anyhow::bail!("Requête hors projet"),
            Operation::List => Ok(Reply::Entries(
                directory.directory(leaf(path))?.list()?.finish(),
            )),
            Operation::ReadImage => {
                let file = directory.document(&name)?;
                let size = file.metadata()?.len();
                ensure!(size <= crate::raster::MAX_FILE, crate::raster::TOO_LARGE);
                let mut bytes = Vec::with_capacity(size as usize);
                file.take(size + 1).read_to_end(&mut bytes)?;
                ensure!(bytes.len() as u64 == size, "La taille de l’image a changé");
                Ok(Reply::Image(crate::raster::decode(&bytes)?))
            }
            Operation::Read => {
                let (text, read_only) = directory.read(&name)?;
                Ok(Reply::Document(text, current, read_only))
            }
            Operation::NewFile => {
                directory.directory(".")?.list()?.require_space()?;
                directory.create(&name)?;
                Ok(Reply::Created(current))
            }
            Operation::NewFolder => {
                directory.create_folder(leaf(path))?;
                Ok(Reply::Created(DocumentParent::Untracked))
            }
            Operation::Copy(text) => {
                directory.publish(&name, None, text, || Ok(()))?;
                Ok(Reply::Created(current))
            }
            Operation::Save { base, text, parent } => {
                ensure!(
                    parent == &current,
                    "Le dossier du fichier a changé. Enregistrez une copie."
                );
                directory.publish(&name, Some(base), text, || Ok(()))?;
                Ok(Reply::Saved)
            }
        }
    }
}

#[cfg(any(target_env = "sim", test))]
pub(super) fn check_isolation(root: &Path) -> Result<()> {
    use super::valid;
    use std::{fs, os::unix::fs::symlink};
    let large = root.join("large");
    fs::create_dir(&large)?;
    File::create_new(large.join(".DS_Store"))?;
    for index in 0..super::MAX_ENTRIES - 2 {
        File::create_new(large.join(index.to_string()))?;
    }
    let documents = Directory::open(root)?;
    let large_project = LocalProject::new("large".into());
    documents.perform(&large_project, "last", &Operation::NewFile)?;
    for operation in [Operation::NewFile, Operation::NewFolder] {
        ensure!(
            documents
                .perform(&large_project, "overflow", &operation)
                .is_err()
        );
        let reopened = Directory::open(&large)?;
        ensure!(reopened.create_folder("project").is_err());
        ensure!(reopened.list()?.finish().len() == super::MAX_ENTRIES - 1);
    }
    documents.perform(&large_project, "rescue", &Operation::Copy("draft".into()))?;
    ensure!(fs::read_to_string(large.join("rescue"))? == "draft");
    let error = Directory::open(&large)?
        .list()
        .err()
        .context("unbounded listing")?;
    ensure!(error.to_string().contains("Dossier trop volumineux"));
    documents.create_folder("project")?;
    let session = LocalProject::new("project".into());
    documents.perform(&session, "", &Operation::List)?;
    documents.create_folder("outside")?;
    ensure!(!valid(".DS_Store") && !valid(&format!(".zed-{}", Uuid::new_v4())));
    for (name, operation) in [
        (".zed-notes", Operation::NewFolder),
        (".zed-file", Operation::NewFile),
    ] {
        ensure!(valid(name));
        documents.perform(&session, name, &operation)?;
        let Reply::Entries(entries) = documents.perform(&session, "", &Operation::List)? else {
            anyhow::bail!("missing listing")
        };
        ensure!(
            entries.iter().any(|entry| entry.name == name
                && entry.folder == matches!(operation, Operation::NewFolder))
        );
    }
    let outside = root.join("outside/file");
    fs::write(&outside, "original")?;
    let project = documents.directory("project")?;
    project.create_folder("folder")?;
    let folder = project.directory("folder")?;
    let path = root.join("project/folder");
    fs::rename(&path, root.join("project/moved"))?;
    symlink(root.join("outside"), &path)?;
    folder.create(c"new")?;
    ensure!(!root.join("outside/new").exists());
    for operation in [
        Operation::Read,
        Operation::NewFolder,
        Operation::NewFile,
        Operation::Copy("copy".into()),
        Operation::Save {
            parent: DocumentParent::Untracked,
            base: "original".into(),
            text: "edited".into(),
        },
    ] {
        ensure!(
            documents
                .perform(&session, "folder/file", &operation)
                .is_err()
        );
    }
    fs::hard_link(&outside, root.join("project/link"))?;
    ensure!(
        documents
            .perform(&session, "link", &Operation::Read)
            .is_err()
    );
    ensure!(fs::read_to_string(outside)? == "original");
    let file = root.join("project/document");
    fs::write(&file, "base")?;
    ensure!(
        project
            .publish(c"document", Some("base"), "edit", || {
                let other = root.join("replacement");
                fs::write(&other, "external")?;
                fs::rename(other, &file)?;
                Ok(())
            })
            .is_err()
    );
    ensure!(fs::read_to_string(&file)? == "external");
    ensure!(
        project
            .publish(c"document", Some("external"), "edit", || {
                fs::remove_file(&file)?;
                Ok(())
            })
            .is_err()
    );
    ensure!(!file.try_exists()?);
    fs::write(&file, "base")?;
    fs::set_permissions(&file, std::os::unix::fs::PermissionsExt::from_mode(0o640))?;
    let original = file.metadata()?;
    let tag = c"org.zed.test.tag";
    let value = b"tag\0value";
    check(unsafe {
        fsetxattr(
            File::open(&file)?.as_raw_fd(),
            tag.as_ptr(),
            value.as_ptr(),
            value.len(),
            0,
            0,
        )
    })?;
    const UF_NODUMP: u32 = 0x1;
    check(unsafe { fchflags(File::open(&file)?.as_raw_fd(), UF_TRACKED | UF_NODUMP) })?;
    let error = project
        .publish(c"document", Some("base"), "lost", || Ok(()))
        .err()
        .context("unsupported file flags discarded")?;
    ensure!(error.to_string() == METADATA_ERROR);
    ensure!(fs::read_to_string(&file)? == "base");
    check(unsafe { fchflags(File::open(&file)?.as_raw_fd(), UF_TRACKED) })?;
    ensure!(file.metadata()?.st_flags() == UF_TRACKED);
    for text in ["base", "edit"] {
        project.publish(c"document", Some("base"), text, || Ok(()))?;
        ensure!(file.metadata()?.st_flags() == UF_TRACKED, "tracking lost");
        ensure!(fs::read_to_string(&file)? == text);
        ensure!(attribute(&File::open(&file)?, tag, value.len())? == value);
    }
    let saved = file.metadata()?;
    ensure!(saved.uid() == original.uid() && saved.gid() == original.gid());
    ensure!(saved.mode() & 0o777 == 0o640);
    ensure!(fs::read_to_string(&file)? == "edit");
    let error = project
        .publish(c"document", Some("edit"), "lost", || {
            fs::set_permissions(&file, std::os::unix::fs::PermissionsExt::from_mode(0o444))?;
            Ok(())
        })
        .err()
        .context("read-only document replaced")?;
    ensure!(error.to_string() == super::READ_ONLY);
    ensure!(
        matches!(documents.perform(&session, "document", &Operation::Read)?,
        Reply::Document(text, _, true) if text == "edit")
    );
    ensure!(
        project
            .publish(c"document", Some("edit"), "lost", || Ok(()))
            .is_err()
    );
    ensure!(fs::read_to_string(&file)? == "edit" && file.metadata()?.permissions().readonly());
    let copy = root.join("project/copy");
    ensure!(
        project
            .publish(c"copy", None, "contents", || {
                ensure!(!copy.try_exists()?);
                anyhow::bail!("Interrupted")
            })
            .is_err()
    );
    ensure!(!copy.try_exists()?);
    project.publish(c"copy", None, "retry", || Ok(()))?;
    ensure!(
        project
            .publish(c"copy", None, "overwrite", || Ok(()))
            .is_err()
    );
    ensure!(fs::read_to_string(copy)? == "retry");
    for entry in fs::read_dir(root.join("project"))? {
        ensure!(!super::reserved(&entry?.file_name().to_string_lossy()));
    }

    let source = root.join("project/src");
    let previous = root.join("project/old");
    fs::create_dir_all(source.join("nested"))?;
    fs::write(source.join("config"), "template")?;
    let save_config = Operation::Save {
        parent: DocumentParent::Untracked,
        base: "template".into(),
        text: "reopened".into(),
    };
    ensure!(
        documents
            .perform(&session, "src/config", &save_config)
            .is_err()
    );
    let open = |path, operation| -> Result<DocumentParent> {
        match documents.perform(&session, path, &operation)? {
            Reply::Document(_, parent, _) | Reply::Created(parent) => Ok(parent),
            _ => anyhow::bail!("missing document parent"),
        }
    };
    let config = open("src/config", Operation::Read)?;
    let new = open("src/nested/new", Operation::NewFile)?;
    let copy = open("src/nested/copy", Operation::Copy("draft".into()))?;
    fs::rename(&source, &previous)?;
    fs::create_dir_all(source.join("nested"))?;
    documents.perform(&session, "src", &Operation::List)?;
    documents.perform(&session, "src/rescue", &Operation::Copy("edits".into()))?;
    for (path, base, parent) in [
        ("config", "template", config),
        ("nested/new", "", new),
        ("nested/copy", "draft", copy),
    ] {
        fs::write(source.join(path), base)?;
        let save = Operation::Save {
            parent,
            base: base.into(),
            text: "edits".into(),
        };
        let error = documents
            .perform(&session.clone(), &format!("src/{path}"), &save)
            .err()
            .context("save redirected to replacement folder")?;
        ensure!(error.to_string().contains("dossier du fichier a changé"));
        ensure!(fs::read_to_string(previous.join(path))? == base);
        ensure!(fs::read_to_string(source.join(path))? == base);
    }
    let reopened = open("src/config", Operation::Read)?;
    // Reopening must not authorize an old or unbound save.
    ensure!(
        documents
            .perform(&session, "src/config", &save_config)
            .is_err()
    );
    documents.perform(
        &session,
        "src/config",
        &Operation::Save {
            parent: reopened,
            base: "template".into(),
            text: "reopened".into(),
        },
    )?;
    ensure!(fs::read_to_string(source.join("config"))? == "reopened");
    ensure!(fs::read_to_string(previous.join("config"))? == "template");

    let snapshot = session.clone();
    fs::rename(root.join("project"), root.join("original"))?;
    documents.create_folder("project")?;
    fs::write(&file, "edit")?;
    for (name, operation) in [
        ("", Operation::List),
        ("document", Operation::Read),
        ("new", Operation::NewFile),
        ("folder", Operation::NewFolder),
        ("copy", Operation::Copy("draft".into())),
        (
            "document",
            Operation::Save {
                parent: DocumentParent::Untracked,
                base: "edit".into(),
                text: "draft".into(),
            },
        ),
    ] {
        let error = documents
            .perform(&snapshot, name, &operation)
            .err()
            .context("project replaced")?;
        ensure!(error.to_string().contains("dossier local a changé"));
    }
    ensure!(fs::read_to_string(&file)? == "edit");
    ensure!(fs::read_to_string(root.join("original/document"))? == "edit");
    ensure!(fs::read_dir(root.join("project"))?.count() == 1);
    let super::Project::Local(reopened) = super::Project::Local(session).for_open() else {
        anyhow::bail!("missing local project")
    };
    documents.perform(&reopened, "", &Operation::List)?;
    ensure!(reopened != snapshot);
    ensure!(
        matches!(documents.perform(&reopened, "document", &Operation::Read)?, Reply::Document(text, _, false) if text == "edit")
    );
    Ok(())
}

/// Keep the actual local destination open while the user chooses and while
/// SSH reads the source. Never reopen an unverified directory for a write.
pub(crate) struct DownloadFolder {
    directory: Directory,
    pub path: String,
    pub folders: Vec<String>,
}

impl DownloadFolder {
    fn open(path: String) -> Result<Self> {
        super::validate(&path)?;
        let root = Directory::open(&super::projects())?;
        let directory = if path.is_empty() {
            root
        } else {
            root.directory(&path)?
        };
        let folders = directory
            .directory(".")?
            .list()?
            .finish()
            .into_iter()
            .filter(|e| e.folder && (!path.is_empty() || !e.name.starts_with('.')))
            .map(|e| e.name)
            .collect();
        Ok(Self {
            directory,
            path,
            folders,
        })
    }
    pub fn root() -> Result<Self> {
        Self::open(String::new())
    }
    pub fn browse(&self, child: Option<&str>) -> Result<Self> {
        let path = if let Some(name) = child {
            ensure!(self.folders.iter().any(|e| e == name), "Dossier absent");
            super::join(&self.path, name)
        } else {
            parent(&self.path).to_owned()
        };
        let result = Self::open(path)?;
        self.recheck()?;
        Ok(result)
    }
    fn recheck(&self) -> Result<()> {
        let root = Directory::open(&super::projects())?;
        let current = if self.path.is_empty() {
            root
        } else {
            root.directory(&self.path)?
        };
        ensure!(
            current.identity()? == self.directory.identity()?,
            "Dossier de destination modifié"
        );
        Ok(())
    }
    pub fn download(
        &self,
        project: &super::Project,
        pin: Option<String>,
        source: std::sync::Arc<super::RenameSource>,
        new_name: &str,
    ) -> Result<(String, usize, usize)> {
        ensure!(
            matches!(project, super::Project::Server(_)) && !source.path.is_empty(),
            "Sélectionnez un fichier ou un dossier distant"
        );
        self.recheck()?;
        let name = leaf(&source.path);
        let fresh = self.path.is_empty();
        let target = if fresh {
            super::check_clone_name(new_name)?;
            super::join(new_name, name)
        } else {
            ensure!(new_name.is_empty(), "Projet déjà choisi");
            let listing = self.directory.directory(".")?.list()?;
            listing.require_space()?;
            ensure!(
                !listing.entries.iter().any(|entry| entry.name == name),
                super::NAME_TAKEN
            );
            super::join(&self.path, name)
        };
        let Reply::Downloaded(nodes) = super::perform(
            project,
            &source.path,
            &Operation::Download(source.clone()),
            pin,
        )?
        else {
            anyhow::bail!("Connexion SSH à vérifier")
        };
        let mut files = 0;
        let mut bytes = 0;
        for node in &nodes {
            if let Some(data) = &node.payload {
                files += 1;
                bytes += data.bytes.len();
            }
        }
        if fresh {
            // The new project must not become visible until it is complete.
            let stage = tempfile::Builder::new()
                .prefix("download-")
                .tempdir_in(super::data())?;
            let parent = Directory::open(stage.path())?;
            parent.create_folder("project")?;
            parent.directory("project")?.install_snapshot(
                name,
                source.folder,
                &nodes,
                || Ok(()),
                || Ok(()),
            )?;
            self.recheck()?;
            self.directory.install_project(stage.path(), new_name)?;
        } else {
            self.directory.install_snapshot(
                name,
                source.folder,
                &nodes,
                || self.recheck(),
                || Ok(()),
            )?;
        }
        Ok((target, files, bytes))
    }
}
