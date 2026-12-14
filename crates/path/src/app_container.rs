//! Paths that Zed stores across launches of the app.
//!
//! iOS moves the data container of an app to a new directory each time it installs or updates
//! the app, and keeps its contents. An absolute path inside the container stops existing after
//! the move. On iOS, Zed therefore stores the paths inside the container relative to its root,
//! which is the home directory of the app, and resolves them against the current root when it
//! reads them back. Zed only stores absolute paths with these functions, so a relative stored
//! path always denotes a path inside the container.
//!
//! On other platforms, Zed stores paths unchanged.

use std::{
    borrow::Cow,
    path::{Path, PathBuf},
};

/// The data container of an iOS app, whose root is the home directory of the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppContainer {
    root: PathBuf,
    /// The root with symbolic links resolved, as it appears in canonicalized paths, when it
    /// differs from `root`. On devices, `/var` links to `/private/var`.
    canonical_root: Option<PathBuf>,
}

impl AppContainer {
    pub fn new(root: PathBuf) -> Self {
        let canonical_root = std::fs::canonicalize(&root)
            .ok()
            .filter(|canonical_root| canonical_root != &root);
        Self {
            root,
            canonical_root,
        }
    }

    /// Returns the container of the running app on iOS, and `None` on other platforms.
    pub fn current() -> Option<&'static Self> {
        #[cfg(target_os = "ios")]
        {
            static CURRENT: std::sync::OnceLock<Option<AppContainer>> = std::sync::OnceLock::new();
            CURRENT
                .get_or_init(|| std::env::home_dir().map(AppContainer::new))
                .as_ref()
        }
        #[cfg(not(target_os = "ios"))]
        {
            None
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Returns the form in which Zed stores `path`: relative to the root of the container when
    /// `path` is inside it, with `.` for the root itself, and `path` unchanged otherwise.
    pub fn to_stored<'a>(&self, path: &'a Path) -> Cow<'a, Path> {
        let relative_path = std::iter::once(&self.root)
            .chain(self.canonical_root.as_ref())
            .find_map(|root| path.strip_prefix(root).ok());
        match relative_path {
            Some(relative_path) if relative_path.as_os_str().is_empty() => {
                Cow::Borrowed(Path::new("."))
            }
            Some(relative_path) => Cow::Borrowed(relative_path),
            None => Cow::Borrowed(path),
        }
    }

    /// Resolves a path stored by [`Self::to_stored`] against the root of the container.
    pub fn from_stored<'a>(&self, path: &'a Path) -> Cow<'a, Path> {
        if path.is_absolute() || path.as_os_str().is_empty() {
            Cow::Borrowed(path)
        } else if path == Path::new(".") {
            Cow::Owned(self.root.clone())
        } else {
            Cow::Owned(self.root.join(path))
        }
    }
}

/// Returns the form in which Zed stores the absolute path `path` on this platform.
///
/// See [`AppContainer::to_stored`].
pub fn to_stored(path: &Path) -> Cow<'_, Path> {
    match AppContainer::current() {
        Some(container) => container.to_stored(path),
        None => Cow::Borrowed(path),
    }
}

/// Resolves a path stored by [`to_stored`] on this platform.
///
/// See [`AppContainer::from_stored`].
pub fn from_stored(path: &Path) -> Cow<'_, Path> {
    match AppContainer::current() {
        Some(container) => container.from_stored(path),
        None => Cow::Borrowed(path),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn container(root: &str) -> AppContainer {
        AppContainer {
            root: PathBuf::from(root),
            canonical_root: None,
        }
    }

    #[test]
    fn test_paths_in_the_container_are_stored_relative_to_its_root() {
        let old_container = container("/Containers/Data/Application/OLD");
        let new_container = container("/Containers/Data/Application/NEW");

        for (path, stored) in [
            (
                "/Containers/Data/Application/OLD/Documents/project",
                "Documents/project",
            ),
            ("/Containers/Data/Application/OLD/Documents", "Documents"),
            ("/Containers/Data/Application/OLD", "."),
            ("/Containers/Data/Application/OLD/", "."),
            (
                "/Containers/Data/Application/OLDER/Documents",
                "/Containers/Data/Application/OLDER/Documents",
            ),
            (
                "/Containers/Data/Application",
                "/Containers/Data/Application",
            ),
            ("/home/user/project", "/home/user/project"),
        ] {
            assert_eq!(
                old_container.to_stored(Path::new(path)),
                Path::new(stored),
                "{path}"
            );
        }

        for (stored, path) in [
            (
                "Documents/project",
                "/Containers/Data/Application/NEW/Documents/project",
            ),
            (".", "/Containers/Data/Application/NEW"),
            ("/home/user/project", "/home/user/project"),
            ("", ""),
        ] {
            assert_eq!(
                new_container.from_stored(Path::new(stored)),
                Path::new(path),
                "{stored}"
            );
        }

        let path = Path::new("/Containers/Data/Application/OLD/Documents/project/src/main.rs");
        assert_eq!(
            new_container.from_stored(&old_container.to_stored(path)),
            Path::new("/Containers/Data/Application/NEW/Documents/project/src/main.rs")
        );
    }

    #[test]
    fn test_canonicalized_paths_in_the_container_are_stored_relative_to_its_root() {
        let container = AppContainer {
            root: PathBuf::from("/var/mobile/Containers/Data/Application/ID"),
            canonical_root: Some(PathBuf::from(
                "/private/var/mobile/Containers/Data/Application/ID",
            )),
        };
        assert_eq!(
            container.to_stored(Path::new(
                "/private/var/mobile/Containers/Data/Application/ID/Documents/project"
            )),
            Path::new("Documents/project")
        );
        assert_eq!(
            container.from_stored(Path::new("Documents/project")),
            Path::new("/var/mobile/Containers/Data/Application/ID/Documents/project")
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn test_container_finds_the_canonical_root() {
        // `/tmp` links to `/private/tmp` on macOS, as `/var` links to `/private/var` on iOS.
        let container = AppContainer::new(PathBuf::from("/tmp"));
        assert_eq!(
            container.to_stored(Path::new("/private/tmp/project")),
            Path::new("project")
        );
        assert_eq!(
            container.to_stored(Path::new("/tmp/project")),
            Path::new("project")
        );
    }

    #[cfg(not(target_os = "ios"))]
    #[test]
    fn test_paths_are_stored_unchanged_outside_ios() {
        assert_eq!(AppContainer::current(), None);
        let path = Path::new("/Users/zed/project");
        assert!(matches!(to_stored(path), Cow::Borrowed(stored) if stored == path));
        assert!(
            matches!(from_stored(Path::new("project")), Cow::Borrowed(stored) if stored == Path::new("project"))
        );
    }
}
