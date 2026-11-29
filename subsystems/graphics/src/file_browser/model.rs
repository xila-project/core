use super::{FileBrowserMode, FileBrowserStatus};
use alloc::{format, string::String, vec::Vec};
use file_system::{AccessFlags, Entry, Kind, Path};
use io_error::Result;
use task::TaskIdentifier;
use virtual_file_system::{SynchronousDirectory, SynchronousFile, VirtualFileSystem};

pub(crate) const PAGE_SIZE: usize = 16;
pub(crate) const MAX_PATH: usize = 1023;

pub(crate) fn normalize(path: &str) -> Result<String> {
    if !path.starts_with('/') || path.len() > MAX_PATH || path.as_bytes().contains(&0) {
        return Err(io_error::Kind::InvalidPath);
    }
    // VFS resolves dot components, symlinks, and trailing-slash directory
    // requirements. Rewriting them here can silently select a different file.
    Ok(String::from(path))
}
pub(crate) fn parent(path: &str) -> &str {
    match path.rfind('/') {
        Some(0) | None => "/",
        Some(index) => &path[..index],
    }
}
/// The path of `name` in `directory`.
pub(crate) fn join(directory: &str, name: &str) -> String {
    format!("{}/{}", directory.trim_end_matches('/'), name)
}
pub(crate) struct Page {
    pub entries: Vec<Entry>,
    pub more: bool,
}
pub(crate) trait Browser {
    /// Create a directory after checking the caller permissions.
    fn create_directory(&self, _task: TaskIdentifier, _path: &str) -> Result<()> {
        Err(io_error::Kind::Unsupported)
    }
    fn kind(&self, task: TaskIdentifier, path: &str) -> Result<Kind>;
    fn file_access(&self, task: TaskIdentifier, path: &str, write: bool) -> Result<()>;
    fn create_access(&self, task: TaskIdentifier, path: &str) -> Result<()>;
    fn page(&self, task: TaskIdentifier, path: &str, offset: usize) -> Result<Page>;
}
impl Browser for VirtualFileSystem {
    fn create_directory(&self, task: TaskIdentifier, path: &str) -> Result<()> {
        task::block_on(self.create_directory(task, &Path::from_str(path)))
    }
    fn create_access(&self, task: TaskIdentifier, path: &str) -> Result<()> {
        task::block_on(self.check_create_file_access(task, &Path::from_str(path)))
    }
    fn file_access(&self, task: TaskIdentifier, path: &str, write: bool) -> Result<()> {
        // No create/truncate flags: validation must preserve existing contents.
        SynchronousFile::open(
            self,
            task,
            Path::from_str(path),
            if write {
                AccessFlags::Write
            } else {
                AccessFlags::Read
            }
            .into(),
        )?
        .close(self)
    }
    fn kind(&self, task: TaskIdentifier, path: &str) -> Result<Kind> {
        Ok(task::block_on(self.get_statistics_for_task(task, &Path::from_str(path)))?.kind)
    }
    fn page(&self, task: TaskIdentifier, path: &str, offset: usize) -> Result<Page> {
        let mut directory = SynchronousDirectory::open(self, task, Path::from_str(path))?;
        let mut entries = Vec::with_capacity(PAGE_SIZE);
        let mut skipped = 0;
        while let Some(entry) = directory.read()? {
            if entry.name == "." || entry.name == ".." {
                continue;
            }
            if entry.name.len() > MAX_PATH
                || entry.name.contains('/')
                || entry.name.as_bytes().contains(&0)
            {
                continue;
            }
            if skipped < offset {
                skipped += 1;
                continue;
            }
            if entries.len() == PAGE_SIZE {
                return Ok(Page {
                    entries,
                    more: true,
                });
            }
            entries.push(entry);
        }
        Ok(Page {
            entries,
            more: false,
        })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sort {
    Name,
    Size,
    Modification,
}

pub(crate) struct Model {
    pub caller: TaskIdentifier,
    pub mode: FileBrowserMode,
    pub status: FileBrowserStatus,
    pub directory: String,
    pub offset: usize,
    pub page: Page,
    pub selected: Option<String>,
    pub sort: Sort,
}
impl Model {
    pub(crate) fn new(caller: TaskIdentifier, mode: FileBrowserMode) -> Self {
        Self {
            caller,
            mode,
            status: FileBrowserStatus::Pending,
            directory: String::from("/"),
            offset: 0,
            page: Page {
                entries: Vec::new(),
                more: false,
            },
            selected: None,
            sort: Sort::Name,
        }
    }
    pub(crate) fn navigate(
        &mut self,
        browser: &impl Browser,
        path: &str,
        offset: usize,
    ) -> Result<()> {
        if self.status != FileBrowserStatus::Pending {
            return Err(io_error::Kind::InvalidArgument);
        }
        let path = normalize(path)?;
        let page = browser.page(self.caller, &path, offset)?;
        self.directory = path;
        self.offset = offset;
        self.page = page;
        self.sort_page();
        Ok(())
    }
    /// Shared activation for pointer confirmation and either keyboard.
    /// File modes enter directories; directory mode selects the typed directory.
    /// Returns true when the caller should refresh its directory listing.
    pub(crate) fn activate(&mut self, browser: &impl Browser, path: &str) -> Result<bool> {
        let path = normalize(path)?;
        if self.mode != FileBrowserMode::Directory
            && matches!(browser.kind(self.caller, &path), Ok(Kind::Directory))
        {
            self.navigate(browser, &path, 0)?;
            Ok(true)
        } else {
            self.confirm(browser, &path)?;
            Ok(false)
        }
    }

    pub(crate) fn confirm(&mut self, browser: &impl Browser, path: &str) -> Result<()> {
        if self.status != FileBrowserStatus::Pending {
            return Err(io_error::Kind::InvalidArgument);
        }
        let path = normalize(path)?;
        match (self.mode, browser.kind(self.caller, &path)) {
            (FileBrowserMode::Directory | FileBrowserMode::Browse, Ok(Kind::Directory)) => {
                let _ = browser.page(self.caller, &path, 0)?;
            }
            (
                FileBrowserMode::OpenFile | FileBrowserMode::SaveFile | FileBrowserMode::Browse,
                Ok(Kind::File),
            ) => {
                browser.file_access(self.caller, &path, self.mode == FileBrowserMode::SaveFile)?;
            }
            (FileBrowserMode::SaveFile, Err(io_error::Kind::NotFound)) => {
                if browser.kind(self.caller, parent(&path))? != Kind::Directory {
                    return Err(io_error::Kind::NotADirectory);
                }
                browser.create_access(self.caller, &path)?;
            }
            (_, Err(error)) => return Err(error),
            (FileBrowserMode::Directory, _) => return Err(io_error::Kind::NotADirectory),
            _ => return Err(io_error::Kind::IsADirectory),
        }
        self.selected = Some(path);
        self.status = FileBrowserStatus::Selected;
        Ok(())
    }
    fn sort_page(&mut self) {
        match self.sort {
            Sort::Name => self.page.entries.sort_by(|a, b| a.name.cmp(&b.name)),
            Sort::Size => self.page.entries.sort_by_key(|a| a.size),
            Sort::Modification => self.page.entries.sort_by_key(|a| a.modification),
        }
    }

    pub(crate) fn set_sort(&mut self, browser: &impl Browser, sort: Sort) -> Result<()> {
        if self.status != FileBrowserStatus::Pending {
            return Err(io_error::Kind::InvalidArgument);
        }
        self.sort = sort;
        self.navigate(browser, &self.directory.clone(), self.offset)
    }

    pub(crate) fn new_folder(&mut self, browser: &impl Browser, name: &str) -> Result<()> {
        if self.status != FileBrowserStatus::Pending {
            return Err(io_error::Kind::InvalidArgument);
        }
        if name.is_empty() || name.contains('/') || name.as_bytes().contains(&0) {
            return Err(io_error::Kind::InvalidPath);
        }
        let path = normalize(&join(&self.directory, name))?;
        browser.create_directory(self.caller, &path)?;
        self.navigate(browser, &self.directory.clone(), self.offset)
    }

    pub(crate) fn cancel(&mut self) {
        if self.status == FileBrowserStatus::Pending {
            self.status = FileBrowserStatus::Cancelled;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_vfs_components_and_enforces_byte_bounds() {
        assert_eq!(normalize("//a/./b/../c/").unwrap(), "//a/./b/../c/");
        assert_eq!(normalize("/../../a").unwrap(), "/../../a");
        assert!(normalize("relative").is_err());
        assert!(normalize("/a\0b").is_err());
        assert!(normalize(&alloc::format!("/{}", "a".repeat(1023))).is_err());
        assert_eq!(
            normalize(&alloc::format!("/{}", "a".repeat(1022)))
                .unwrap()
                .len(),
            1023
        );
    }
}

#[cfg(test)]
mod behavior_tests {
    use super::*;
    use alloc::vec::Vec;
    use core::cell::RefCell;
    struct Backend {
        calls: RefCell<Vec<TaskIdentifier>>,
    }
    impl Browser for Backend {
        fn create_access(&self, task: TaskIdentifier, _path: &str) -> Result<()> {
            self.calls.borrow_mut().push(task);
            Ok(())
        }
        fn file_access(&self, task: TaskIdentifier, _: &str, _: bool) -> Result<()> {
            self.calls.borrow_mut().push(task);
            Ok(())
        }
        fn kind(&self, task: TaskIdentifier, path: &str) -> Result<Kind> {
            self.calls.borrow_mut().push(task);
            match path {
                "/" => Ok(Kind::Directory),
                "/file" => Ok(Kind::File),
                "/missing" => Err(io_error::Kind::NotFound),
                _ => Err(io_error::Kind::PermissionDenied),
            }
        }
        fn page(&self, task: TaskIdentifier, path: &str, offset: usize) -> Result<Page> {
            self.calls.borrow_mut().push(task);
            if path != "/" {
                return Err(io_error::Kind::PermissionDenied);
            }
            let mut entries = Vec::new();
            for i in offset..core::cmp::min(offset + PAGE_SIZE, 33) {
                entries.push(Entry::new(
                    i as _,
                    alloc::format!("entry{i}"),
                    Kind::File,
                    0,
                    file_system::Time::new(0),
                ));
            }
            Ok(Page {
                entries,
                more: offset + PAGE_SIZE < 33,
            })
        }
    }
    #[test]
    fn pages_and_errors_preserve_directory_and_caller_identity() {
        let backend = Backend {
            calls: RefCell::new(Vec::new()),
        };
        let caller = TaskIdentifier::new(42);
        let mut model = Model::new(caller, FileBrowserMode::OpenFile);
        model.navigate(&backend, "/", 0).unwrap();
        assert_eq!(model.page.entries.len(), 16);
        assert!(model.page.more);
        model.navigate(&backend, "/", 16).unwrap();
        assert_eq!(model.page.entries[0].name, "entry16");
        model.navigate(&backend, "/", 32).unwrap();
        assert_eq!(model.page.entries.len(), 1);
        assert!(!model.page.more);
        assert_eq!(
            model.navigate(&backend, "/private", 0),
            Err(io_error::Kind::PermissionDenied)
        );
        assert_eq!(model.directory, "/");
        assert_eq!(model.offset, 32);
        assert!(backend.calls.borrow().iter().all(|id| *id == caller));
    }
    #[test]
    fn modes_cancel_and_save_do_not_create_files() {
        let backend = Backend {
            calls: RefCell::new(Vec::new()),
        };
        let mut model = Model::new(TaskIdentifier::new(7), FileBrowserMode::OpenFile);
        assert!(model.confirm(&backend, "/").is_err());
        assert!(model.confirm(&backend, "/missing").is_err());
        model.confirm(&backend, "/file").unwrap();
        assert_eq!(model.status, FileBrowserStatus::Selected);
        assert_eq!(model.selected.as_deref(), Some("/file"));
        let mut model = Model::new(TaskIdentifier::new(7), FileBrowserMode::Directory);
        assert!(model.confirm(&backend, "/file").is_err());
        model.confirm(&backend, "/").unwrap();
        let mut model = Model::new(TaskIdentifier::new(7), FileBrowserMode::SaveFile);
        model.confirm(&backend, "/missing").unwrap();
        assert_eq!(model.selected.as_deref(), Some("/missing"));
        let mut model = Model::new(TaskIdentifier::new(7), FileBrowserMode::OpenFile);
        model.cancel();
        assert_eq!(model.status, FileBrowserStatus::Cancelled);
        assert!(model.selected.is_none());
        assert!(model.confirm(&backend, "/file").is_err());
    }
}

#[cfg(test)]
mod activation_tests {
    use super::*;
    struct BrowserFixture;
    impl Browser for BrowserFixture {
        fn kind(&self, _: TaskIdentifier, path: &str) -> Result<Kind> {
            if path == "/" {
                Ok(Kind::Directory)
            } else {
                Ok(Kind::File)
            }
        }
        fn file_access(&self, _: TaskIdentifier, _: &str, _: bool) -> Result<()> {
            Ok(())
        }
        fn create_access(&self, _: TaskIdentifier, _: &str) -> Result<()> {
            Ok(())
        }
        fn page(&self, _: TaskIdentifier, _: &str, _: usize) -> Result<Page> {
            Ok(Page {
                entries: Vec::new(),
                more: false,
            })
        }
    }
    #[test]
    fn same_activation_browses_directories_and_selects_files_in_file_mode() {
        let mut model = Model::new(TaskIdentifier::new(42), FileBrowserMode::OpenFile);
        assert_eq!(model.activate(&BrowserFixture, "/"), Ok(true));
        assert_eq!(model.status, FileBrowserStatus::Pending);
        assert_eq!(model.activate(&BrowserFixture, "/file"), Ok(false));
        assert_eq!(model.selected.as_deref(), Some("/file"));
        let mut directory = Model::new(TaskIdentifier::new(42), FileBrowserMode::Directory);
        assert_eq!(directory.activate(&BrowserFixture, "/"), Ok(false));
        assert_eq!(directory.selected.as_deref(), Some("/"));
    }
}

#[cfg(test)]
mod boundary_tests {
    use super::*;
    use alloc::{format, vec::Vec};
    use core::cell::RefCell;

    struct LargeBrowser {
        created: RefCell<Vec<String>>,
    }

    impl Browser for LargeBrowser {
        fn kind(&self, _: TaskIdentifier, path: &str) -> Result<Kind> {
            if matches!(path, "/" | "/new" | "/existing") {
                Ok(Kind::Directory)
            } else {
                Ok(Kind::File)
            }
        }

        fn file_access(&self, _: TaskIdentifier, _: &str, _: bool) -> Result<()> {
            Ok(())
        }

        fn create_access(&self, _: TaskIdentifier, _: &str) -> Result<()> {
            Ok(())
        }

        fn create_directory(&self, _: TaskIdentifier, path: &str) -> Result<()> {
            if path == "/existing" {
                return Err(io_error::Kind::AlreadyExists);
            }
            self.created.borrow_mut().push(String::from(path));
            Ok(())
        }

        fn page(&self, _: TaskIdentifier, _: &str, offset: usize) -> Result<Page> {
            let end = core::cmp::min(offset + PAGE_SIZE, 500);
            let entries = (offset..end)
                .map(|index| {
                    Entry::new(
                        index as _,
                        format!("entry{:03}", 500 - index),
                        Kind::File,
                        (500 - index) as _,
                        file_system::Time::new(index as _),
                    )
                })
                .collect();
            Ok(Page {
                entries,
                more: end < 500,
            })
        }
    }

    #[test]
    fn pages_cross_the_128_entry_boundary_and_reach_500_entries() {
        let browser = LargeBrowser {
            created: RefCell::new(Vec::new()),
        };
        let mut model = Model::new(TaskIdentifier::new(1), FileBrowserMode::Browse);
        model.navigate(&browser, "/", 112).unwrap();
        assert_eq!(model.page.entries.len(), PAGE_SIZE);
        model.navigate(&browser, "/", 128).unwrap();
        assert_eq!(model.page.entries[0].name, "entry357");
        model.navigate(&browser, "/", 496).unwrap();
        assert_eq!(model.page.entries.len(), 4);
        assert!(!model.page.more);
    }

    #[test]
    fn sorts_by_name_size_and_modification_date() {
        let browser = LargeBrowser {
            created: RefCell::new(Vec::new()),
        };
        let mut model = Model::new(TaskIdentifier::new(1), FileBrowserMode::Browse);
        model.navigate(&browser, "/", 0).unwrap();
        assert_eq!(model.page.entries[0].name, "entry485");
        model.set_sort(&browser, Sort::Size).unwrap();
        assert_eq!(model.page.entries[0].size, 485);
        model.set_sort(&browser, Sort::Modification).unwrap();
        assert_eq!(
            model.page.entries[0].modification,
            file_system::Time::new(0)
        );
        model.set_sort(&browser, Sort::Name).unwrap();
        assert_eq!(model.page.entries[0].name, "entry485");
    }

    #[test]
    fn creates_new_folders_and_rejects_invalid_or_existing_names() {
        let browser = LargeBrowser {
            created: RefCell::new(Vec::new()),
        };
        let mut model = Model::new(TaskIdentifier::new(1), FileBrowserMode::Browse);
        model.navigate(&browser, "/", 0).unwrap();
        model.new_folder(&browser, "new").unwrap();
        assert_eq!(browser.created.borrow().as_slice(), ["/new"]);
        assert_eq!(
            model.new_folder(&browser, "bad/name"),
            Err(io_error::Kind::InvalidPath)
        );
        assert_eq!(
            model.new_folder(&browser, "existing"),
            Err(io_error::Kind::AlreadyExists)
        );
    }
}
