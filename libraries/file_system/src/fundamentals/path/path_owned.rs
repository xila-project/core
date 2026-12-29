use core::{
    fmt::{self, Display, Formatter},
    ops::Deref,
};

use alloc::string::String;

use super::Path;

/// An owned path. See [`Path`] for its rules.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct PathOwned(String);

impl PathOwned {
    /// Remove the last component. Returns false, and changes nothing, for the
    /// root and for an empty path.
    pub fn pop(&mut self) -> bool {
        let Some(length) = self.go_parent().map(Path::get_length) else {
            return false;
        };
        self.0.truncate(length);
        true
    }

    /// Remove `.` components, empty components and the `..` components that
    /// follow a name, without file system access.
    ///
    /// An absolute path stays absolute: `..` at the root is the root, as in
    /// POSIX. A relative path stays relative: it keeps its leading `..`
    /// components, and an empty result is `.`.
    pub fn canonicalize(self) -> Self {
        let mut canonical = Self(String::with_capacity(self.get_length()));
        if self.is_absolute() {
            canonical.0.push('/');
        }
        for component in self.0.split('/') {
            match component {
                "" | "." => {}
                ".." if canonical.get_file_name().is_some() => {
                    canonical.pop();
                }
                ".." if self.is_absolute() => {}
                _ => {
                    if !canonical.is_empty() && !canonical.is_root() {
                        canonical.0.push('/');
                    }
                    canonical.0.push_str(component);
                }
            }
        }
        if canonical.is_empty() {
            canonical.0.push('.');
        }
        canonical
    }
}

impl From<String> for PathOwned {
    fn from(path: String) -> Self {
        Self(path)
    }
}

impl From<&str> for PathOwned {
    fn from(path: &str) -> Self {
        Self(path.into())
    }
}

impl Display for PathOwned {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

impl AsRef<str> for PathOwned {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl Deref for PathOwned {
    type Target = Path;

    fn deref(&self) -> &Self::Target {
        Path::from_str(&self.0)
    }
}

impl AsRef<Path> for PathOwned {
    fn as_ref(&self) -> &Path {
        self
    }
}
