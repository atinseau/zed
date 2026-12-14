/// Expands to a literal so platform-specific hints can use `concat!` without allocating.
#[cfg(any(target_os = "macos", target_os = "ios"))]
#[macro_export]
macro_rules! alt_key_name {
    () => {
        "option"
    };
}

/// Expands to a literal so platform-specific hints can use `concat!` without allocating.
#[cfg(not(any(target_os = "macos", target_os = "ios")))]
#[macro_export]
macro_rules! alt_key_name {
    () => {
        "alt"
    };
}

/// The platform style to use when rendering UI.
///
/// This can be used to abstract over platform differences.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Clone, Copy)]
pub enum PlatformStyle {
    /// Display in macOS style.
    Mac,
    /// Display in Linux style.
    Linux,
    /// Display in Windows style.
    Windows,
}

impl PlatformStyle {
    /// Returns the [`PlatformStyle`] for the current platform.
    pub const fn platform() -> Self {
        if cfg!(any(target_os = "linux", target_os = "freebsd")) {
            Self::Linux
        } else if cfg!(target_os = "windows") {
            Self::Windows
        } else {
            Self::Mac
        }
    }
}
