use anyhow::{Context, Result, ensure};
use std::{
    ffi::{CStr, c_char, c_int, c_void},
    fs::File,
    os::{fd::AsRawFd, unix::ffi::OsStrExt},
    path::Path,
};

type Object = *mut c_void;

#[link(name = "Foundation", kind = "framework")]
#[link(name = "objc")]
unsafe extern "C" {
    fn objc_getClass(name: *const c_char) -> Object;
    fn sel_registerName(name: *const c_char) -> Object;
    fn objc_msgSend();
    fn CFURLCreateFromFileSystemRepresentation(
        allocator: Object,
        bytes: *const u8,
        length: isize,
        directory: u8,
    ) -> Object;
    fn CFEqual(left: Object, right: Object) -> u8;
    fn CFRelease(object: Object);
    fn fcntl(descriptor: c_int, command: c_int, ...) -> c_int;
    static _NSConcreteStackBlock: u8;
}

// NSFileCoordinator's synchronous, nonescaping accessor uses the Apple
// Blocks ABI. It borrows the operation until coordinateWriting returns.
#[repr(C)]
struct Descriptor {
    reserved: usize,
    size: usize,
}
#[repr(C)]
struct Accessor<'a> {
    class: *const u8,
    flags: i32,
    reserved: i32,
    invoke: unsafe extern "C" fn(*mut Accessor<'a>, Object),
    descriptor: *const Descriptor,
    url: Object,
    commit: &'a mut dyn FnMut() -> Result<()>,
    result: Option<Result<()>>,
}

unsafe extern "C" fn invoke(accessor: *mut Accessor<'_>, url: Object) {
    let accessor = unsafe { &mut *accessor };
    accessor.result = Some(if unsafe { CFEqual(accessor.url, url) } == 0 {
        Err(anyhow::anyhow!("Fichier déplacé pendant l’enregistrement"))
    } else {
        (accessor.commit)()
    });
}

pub(super) fn replace(
    directory: &File,
    name: &CStr,
    mut commit: impl FnMut() -> Result<()>,
) -> Result<()> {
    const F_GETPATH: c_int = 50;
    let mut buffer = [0u8; 1024];
    super::local::check(unsafe { fcntl(directory.as_raw_fd(), F_GETPATH, buffer.as_mut_ptr()) })?;
    let directory = std::ffi::OsStr::from_bytes(CStr::from_bytes_until_nul(&buffer)?.to_bytes());
    let path = Path::new(directory).join(name.to_str()?);
    let bytes = path.as_os_str().as_bytes();
    const DESCRIPTOR: Descriptor = Descriptor {
        reserved: 0,
        size: size_of::<Accessor>(),
    };
    const WRITING_FOR_REPLACING: usize = 1 << 3;
    let null = std::ptr::null_mut();
    // Use fixed signatures for objc_msgSend so arm64 passes arguments in registers.
    unsafe {
        let send: unsafe extern "C" fn(Object, Object) -> Object =
            std::mem::transmute(objc_msgSend as *const ());
        let coordinate: unsafe extern "C" fn(
            Object,
            Object,
            Object,
            usize,
            *mut Object,
            *mut Accessor,
        ) = std::mem::transmute(objc_msgSend as *const ());
        let release: unsafe extern "C" fn(Object, Object) =
            std::mem::transmute(objc_msgSend as *const ());
        let coordinator = send(
            objc_getClass(c"NSFileCoordinator".as_ptr()),
            sel_registerName(c"new".as_ptr()),
        );
        ensure!(!coordinator.is_null(), "Coordination indisponible");
        let url =
            CFURLCreateFromFileSystemRepresentation(null, bytes.as_ptr(), bytes.len() as isize, 0);
        let mut accessor = Accessor {
            class: &raw const _NSConcreteStackBlock,
            flags: 0,
            reserved: 0,
            invoke,
            descriptor: &DESCRIPTOR,
            url,
            commit: &mut commit,
            result: None,
        };
        if !url.is_null() {
            coordinate(
                coordinator,
                sel_registerName(c"coordinateWritingItemAtURL:options:error:byAccessor:".as_ptr()),
                url,
                WRITING_FOR_REPLACING,
                std::ptr::null_mut(),
                &mut accessor,
            );
            CFRelease(url);
        }
        release(coordinator, sel_registerName(c"release".as_ptr()));
        accessor
            .result
            .context("Accès au fichier refusé. Réessayez.")?
    }
}
