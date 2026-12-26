use super::{FileBrowserMode, FileBrowserStatus};
use alloc::{format, string::String, vec::Vec};
use core::{cmp::Ordering, ops::Bound, ops::ControlFlow};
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
    /// The number of entries before the first entry of the page.
    pub offset: usize,
    /// Whether entries follow the last entry of the page.
    pub more: bool,
}

/// The place of a page in the `(sort key, name)` order of the directory.
#[derive(Clone, Copy)]
pub(crate) enum Anchor<'a> {
    /// The page holds the smallest entries inside the lower bound.
    From(Bound<&'a Entry>),
    /// The page holds the largest entries inside the upper bound.
    To(Bound<&'a Entry>),
}

pub(crate) trait Browser {
    /// Create a directory after checking the caller permissions.
    fn create_directory(&self, _task: TaskIdentifier, _path: &str) -> Result<()> {
        Err(io_error::Kind::Unsupported)
    }
    fn kind(&self, task: TaskIdentifier, path: &str) -> Result<Kind>;
    fn file_access(&self, task: TaskIdentifier, path: &str, write: bool) -> Result<()>;
    fn create_access(&self, task: TaskIdentifier, path: &str) -> Result<()>;
    /// Read the entries of the directory `path` once, in the order of the file system, until
    /// `visit` breaks.
    fn scan(
        &self,
        task: TaskIdentifier,
        path: &str,
        visit: &mut dyn FnMut(Entry) -> ControlFlow<()>,
    ) -> Result<()>;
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
    fn scan(
        &self,
        task: TaskIdentifier,
        path: &str,
        visit: &mut dyn FnMut(Entry) -> ControlFlow<()>,
    ) -> Result<()> {
        let mut directory = SynchronousDirectory::open(self, task, Path::from_str(path))?;
        while let Some(entry) = directory.read()? {
            if visit(entry).is_break() {
                break;
            }
        }
        Ok(())
    }
}

/// The order of the browser: the sort key, then the name. Names are unique in a directory, so
/// this order is total.
pub(crate) fn order(left: &Entry, right: &Entry, sort: Sort) -> Ordering {
    match sort {
        Sort::Name => Ordering::Equal,
        Sort::Size => left.size.cmp(&right.size),
        Sort::Modification => left.modification.cmp(&right.modification),
    }
    .then_with(|| left.name.cmp(&right.name))
}

/// Whether the browser shows `entry`: not `.` or `..`, and a name that a path can hold.
fn shown(entry: &Entry) -> bool {
    entry.name != "."
        && entry.name != ".."
        && entry.name.len() <= MAX_PATH
        && !entry.name.contains('/')
        && !entry.name.as_bytes().contains(&0)
}

/// Read the page at `anchor` with one directory scan.
///
/// The page buffer has the capacity of one page and stays sorted. Each entry inside the bound
/// goes to its place in the buffer. When the buffer is full, the entry that is farthest from the
/// bound leaves it. So the RAM does not grow with the directory size.
pub(crate) fn read_page(
    browser: &impl Browser,
    task: TaskIdentifier,
    path: &str,
    sort: Sort,
    anchor: Anchor<'_>,
) -> Result<Page> {
    let mut entries: Vec<Entry> = Vec::with_capacity(PAGE_SIZE);
    let mut inside = 0;
    let mut outside = 0;
    browser.scan(task, path, &mut |entry| {
        if !shown(&entry) {
            return ControlFlow::Continue(());
        }
        let is_inside = match anchor {
            Anchor::From(Bound::Included(bound)) => order(&entry, bound, sort).is_ge(),
            Anchor::From(Bound::Excluded(bound)) => order(&entry, bound, sort).is_gt(),
            Anchor::To(Bound::Included(bound)) => order(&entry, bound, sort).is_le(),
            Anchor::To(Bound::Excluded(bound)) => order(&entry, bound, sort).is_lt(),
            Anchor::From(Bound::Unbounded) | Anchor::To(Bound::Unbounded) => true,
        };
        if !is_inside {
            outside += 1;
            return ControlFlow::Continue(());
        }
        inside += 1;
        let position = entries.partition_point(|current| order(current, &entry, sort).is_lt());
        if entries.len() < PAGE_SIZE {
            entries.insert(position, entry);
        } else if matches!(anchor, Anchor::From(_)) {
            // Keep the smallest entries: drop the largest one before the insertion, so that the
            // buffer never grows past its capacity.
            if position < PAGE_SIZE {
                entries.pop();
                entries.insert(position, entry);
            }
        } else if position > 0 {
            // Keep the largest entries: drop the smallest one.
            entries.remove(0);
            entries.insert(position - 1, entry);
        }
        ControlFlow::Continue(())
    })?;
    let (offset, more) = match anchor {
        Anchor::From(_) => (outside, inside > entries.len()),
        Anchor::To(_) => (inside - entries.len(), outside > 0),
    };
    Ok(Page {
        entries,
        offset,
        more,
    })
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
    pub page: Page,
    pub selected: Option<String>,
    /// The existing file that [`FileBrowserMode::SaveFile`] replaces only after the user agrees.
    pub replace: Option<String>,
    pub sort: Sort,
}
impl Model {
    pub(crate) fn new(caller: TaskIdentifier, mode: FileBrowserMode) -> Self {
        Self {
            caller,
            mode,
            status: FileBrowserStatus::Pending,
            directory: String::from("/"),
            page: Page {
                entries: Vec::new(),
                offset: 0,
                more: false,
            },
            selected: None,
            replace: None,
            sort: Sort::Name,
        }
    }
    /// Show the first page of `path`.
    pub(crate) fn navigate(&mut self, browser: &impl Browser, path: &str) -> Result<()> {
        if self.status != FileBrowserStatus::Pending {
            return Err(io_error::Kind::InvalidArgument);
        }
        let path = normalize(path)?;
        let page = read_page(
            browser,
            self.caller,
            &path,
            self.sort,
            Anchor::From(Bound::Unbounded),
        )?;
        self.directory = path;
        self.page = page;
        Ok(())
    }
    /// Show the page of the current directory at `anchor`, which can refer to the current page.
    fn load(
        &mut self,
        browser: &impl Browser,
        anchor: impl FnOnce(&[Entry]) -> Anchor<'_>,
    ) -> Result<()> {
        if self.status != FileBrowserStatus::Pending {
            return Err(io_error::Kind::InvalidArgument);
        }
        let page = read_page(
            browser,
            self.caller,
            &self.directory,
            self.sort,
            anchor(&self.page.entries),
        )?;
        self.page = page;
        Ok(())
    }
    /// Show the page that starts after the entry `index` of the current page.
    pub(crate) fn page_after(&mut self, browser: &impl Browser, index: usize) -> Result<()> {
        self.load(browser, |entries| match entries.get(index) {
            Some(entry) => Anchor::From(Bound::Excluded(entry)),
            None => Anchor::From(Bound::Unbounded),
        })
    }
    /// Show the page that ends before the entry `index` of the current page. When `index` is the
    /// length of the page, the page ends with the last entry of the current page.
    pub(crate) fn page_before(&mut self, browser: &impl Browser, index: usize) -> Result<()> {
        self.load(browser, |entries| {
            match (entries.get(index), entries.last()) {
                (Some(entry), _) => Anchor::To(Bound::Excluded(entry)),
                (None, Some(last)) => Anchor::To(Bound::Included(last)),
                (None, None) => Anchor::From(Bound::Unbounded),
            }
        })
    }
    /// Read the current page again.
    /// The first page reads from the start of the directory, so a new entry that sorts first
    /// stays visible. Other pages read from their first entry, so a new entry before that entry
    /// does not appear on that page.
    pub(crate) fn reload(&mut self, browser: &impl Browser) -> Result<()> {
        let first_page = self.page.offset == 0;
        self.load(browser, |entries| match entries.first() {
            Some(first) if !first_page => Anchor::From(Bound::Included(first)),
            _ => Anchor::From(Bound::Unbounded),
        })
    }
    /// Shared activation for pointer confirmation and either keyboard.
    /// File modes enter directories; directory mode selects the typed directory.
    /// Returns true when the caller should refresh its directory listing.
    pub(crate) fn activate(&mut self, browser: &impl Browser, path: &str) -> Result<bool> {
        let path = normalize(path)?;
        if self.mode != FileBrowserMode::Directory
            && matches!(browser.kind(self.caller, &path), Ok(Kind::Directory))
        {
            self.navigate(browser, &path)?;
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
        self.replace = None;
        match (self.mode, browser.kind(self.caller, &path)) {
            (FileBrowserMode::Directory | FileBrowserMode::Browse, Ok(Kind::Directory)) => {
                // Opening the directory proves that the caller can list it.
                browser.scan(self.caller, &path, &mut |_| ControlFlow::Break(()))?;
            }
            (
                FileBrowserMode::OpenFile | FileBrowserMode::SaveFile | FileBrowserMode::Browse,
                Ok(Kind::File),
            ) => {
                browser.file_access(self.caller, &path, self.mode == FileBrowserMode::SaveFile)?;
                if self.mode == FileBrowserMode::SaveFile {
                    self.replace = Some(path);
                    return Ok(());
                }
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
        self.select(path);
        Ok(())
    }
    fn select(&mut self, path: String) {
        self.selected = Some(path);
        self.status = FileBrowserStatus::Selected;
    }
    /// Apply the answer of the user about [`Self::replace`]. A refusal keeps the browser open.
    pub(crate) fn answer(&mut self, replace: bool) {
        if let Some(path) = self.replace.take()
            && replace
            && self.status == FileBrowserStatus::Pending
        {
            self.select(path);
        }
    }
    /// Change the sort order and show the first page in the new order.
    pub(crate) fn set_sort(&mut self, browser: &impl Browser, sort: Sort) -> Result<()> {
        if self.status != FileBrowserStatus::Pending {
            return Err(io_error::Kind::InvalidArgument);
        }
        self.sort = sort;
        self.navigate(browser, &self.directory.clone())
    }

    pub(crate) fn new_folder(&mut self, browser: &impl Browser, name: &str) -> Result<()> {
        if self.status != FileBrowserStatus::Pending {
            return Err(io_error::Kind::InvalidArgument);
        }
        if name.is_empty()
            || name.contains('/')
            || name.as_bytes().contains(&0)
            || name.chars().any(char::is_control)
        {
            return Err(io_error::Kind::InvalidPath);
        }
        let path = normalize(&join(&self.directory, name))?;
        browser.create_directory(self.caller, &path)?;
        self.reload(browser)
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
        fn scan(
            &self,
            task: TaskIdentifier,
            path: &str,
            visit: &mut dyn FnMut(Entry) -> ControlFlow<()>,
        ) -> Result<()> {
            self.calls.borrow_mut().push(task);
            if path != "/" {
                return Err(io_error::Kind::PermissionDenied);
            }
            for name in [".", ".."] {
                let _ = visit(Entry::new(
                    0,
                    String::from(name),
                    Kind::Directory,
                    0,
                    file_system::Time::new(0),
                ));
            }
            for i in 0..33 {
                let entry = Entry::new(
                    i as _,
                    alloc::format!("entry{i:02}"),
                    Kind::File,
                    0,
                    file_system::Time::new(0),
                );
                if visit(entry).is_break() {
                    break;
                }
            }
            Ok(())
        }
    }
    #[test]
    fn pages_and_errors_preserve_directory_and_caller_identity() {
        let backend = Backend {
            calls: RefCell::new(Vec::new()),
        };
        let caller = TaskIdentifier::new(42);
        let mut model = Model::new(caller, FileBrowserMode::OpenFile);
        model.navigate(&backend, "/").unwrap();
        assert_eq!(model.page.entries.len(), 16);
        assert_eq!(model.page.entries[0].name, "entry00");
        assert!(model.page.more);
        model.page_after(&backend, 15).unwrap();
        assert_eq!(model.page.entries[0].name, "entry16");
        assert_eq!(model.page.offset, 16);
        model.page_after(&backend, 15).unwrap();
        assert_eq!(model.page.entries.len(), 1);
        assert_eq!(model.page.offset, 32);
        assert!(!model.page.more);
        assert_eq!(
            model.navigate(&backend, "/private"),
            Err(io_error::Kind::PermissionDenied)
        );
        assert_eq!(model.directory, "/");
        assert_eq!(model.page.offset, 32);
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
        let mut model = Model::new(TaskIdentifier::new(7), FileBrowserMode::SaveFile);
        model.confirm(&backend, "/file").unwrap();
        assert_eq!(model.replace.as_deref(), Some("/file"));
        assert_eq!(model.status, FileBrowserStatus::Pending);
        model.answer(false);
        assert_eq!(
            (model.status, &model.replace, &model.selected),
            (FileBrowserStatus::Pending, &None, &None)
        );
        model.confirm(&backend, "/file").unwrap();
        model.answer(true);
        assert_eq!(model.status, FileBrowserStatus::Selected);
        assert_eq!(model.selected.as_deref(), Some("/file"));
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
        fn scan(
            &self,
            _: TaskIdentifier,
            _: &str,
            _: &mut dyn FnMut(Entry) -> ControlFlow<()>,
        ) -> Result<()> {
            Ok(())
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
    use core::cell::{Cell, RefCell};

    /// A directory that lists its entries in a shuffled order, with many equal sizes and dates,
    /// and that counts its scans.
    struct ShuffledBrowser {
        count: usize,
        created: RefCell<Vec<String>>,
        scans: Cell<usize>,
    }

    impl ShuffledBrowser {
        fn new(count: usize) -> Self {
            Self {
                count,
                created: RefCell::new(Vec::new()),
                scans: Cell::new(0),
            }
        }

        fn entry(&self, position: usize) -> Entry {
            // 37 and the counts that the tests use are coprime: each index appears once.
            let index = (position * 37) % self.count;
            Entry::new(
                index as _,
                format!("entry{index:03}"),
                Kind::File,
                ((index * 11) % 23) as _,
                file_system::Time::new(((index * 7) % 13) as _),
            )
        }

        /// All entries in the browser order, for comparison.
        fn sorted(&self, sort: Sort) -> Vec<String> {
            let mut all: Vec<_> = (0..self.count)
                .map(|position| self.entry(position))
                .collect();
            all.sort_by(|left, right| order(left, right, sort));
            all.into_iter().map(|entry| entry.name).collect()
        }
    }

    impl Browser for ShuffledBrowser {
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

        fn scan(
            &self,
            _: TaskIdentifier,
            _: &str,
            visit: &mut dyn FnMut(Entry) -> ControlFlow<()>,
        ) -> Result<()> {
            self.scans.update(|scans| scans + 1);
            for position in 0..self.count {
                if visit(self.entry(position)).is_break() {
                    return Ok(());
                }
            }
            for (index, path) in self.created.borrow().iter().enumerate() {
                let entry = Entry::new(
                    (self.count + index) as _,
                    String::from(path.trim_start_matches('/')),
                    Kind::Directory,
                    0,
                    file_system::Time::new(0),
                );
                if visit(entry).is_break() {
                    break;
                }
            }
            Ok(())
        }
    }

    fn names(model: &Model) -> Vec<String> {
        model
            .page
            .entries
            .iter()
            .map(|entry| entry.name.clone())
            .collect()
    }

    /// Walk to the end and back to the start with pages that do not overlap.
    fn walk(browser: &ShuffledBrowser, sort: Sort) {
        let expected = browser.sorted(sort);
        let mut model = Model::new(TaskIdentifier::new(1), FileBrowserMode::Browse);
        model.set_sort(browser, sort).unwrap();
        let mut forward = names(&model);
        let mut pages = 1;
        while model.page.more {
            let scans = browser.scans.get();
            model
                .page_after(browser, model.page.entries.len() - 1)
                .unwrap();
            assert_eq!(browser.scans.get(), scans + 1, "one scan per page");
            assert_eq!(model.page.offset, forward.len());
            forward.extend(names(&model));
            pages += 1;
        }
        assert!(pages > 2, "{sort:?}: more than two pages");
        assert_eq!(forward, expected, "{sort:?}: every entry once, forward");
        let mut backward = names(&model);
        while model.page.offset > 0 {
            let scans = browser.scans.get();
            let offset = model.page.offset;
            model.page_before(browser, 0).unwrap();
            assert_eq!(browser.scans.get(), scans + 1, "one scan per page");
            assert_eq!(model.page.offset + model.page.entries.len(), offset);
            assert!(model.page.more);
            let mut page = names(&model);
            page.extend(backward);
            backward = page;
        }
        assert_eq!(backward, expected, "{sort:?}: every entry once, backward");
    }

    #[test]
    fn size_and_date_sorts_reach_every_entry_once_in_both_directions() {
        for count in [40, 128, 500] {
            let browser = ShuffledBrowser::new(count);
            for sort in [Sort::Name, Sort::Size, Sort::Modification] {
                walk(&browser, sort);
            }
        }
    }

    #[test]
    fn overlapping_pages_keep_the_order() {
        // The view keeps `pool` rows in view when it loads the next or the previous page.
        let browser = ShuffledBrowser::new(100);
        let expected = browser.sorted(Sort::Size);
        let mut model = Model::new(TaskIdentifier::new(1), FileBrowserMode::Browse);
        model.set_sort(&browser, Sort::Size).unwrap();
        let pool = 6;
        while model.page.more {
            model.page_after(&browser, PAGE_SIZE - pool - 1).unwrap();
            let offset = model.page.offset;
            assert_eq!(
                names(&model),
                expected[offset..offset + model.page.entries.len()]
            );
        }
        while model.page.offset > 0 {
            let keep = (PAGE_SIZE - pool).min(model.page.entries.len());
            let first = model.page.entries[0].name.clone();
            model.page_before(&browser, keep).unwrap();
            let offset = model.page.offset;
            assert_eq!(
                names(&model),
                expected[offset..offset + model.page.entries.len()]
            );
            assert!(names(&model).contains(&first));
        }
    }

    #[test]
    fn pages_cross_the_128_entry_boundary_and_reach_500_entries() {
        let browser = ShuffledBrowser::new(501);
        let mut model = Model::new(TaskIdentifier::new(1), FileBrowserMode::Browse);
        model.navigate(&browser, "/").unwrap();
        let scans = browser.scans.get();
        while model.page.offset + PAGE_SIZE <= 128 {
            model.page_after(&browser, PAGE_SIZE - 1).unwrap();
        }
        assert_eq!(model.page.entries[0].name, "entry128");
        while model.page.more {
            model.page_after(&browser, PAGE_SIZE - 1).unwrap();
        }
        assert_eq!(browser.scans.get() - scans, 501 / PAGE_SIZE);
        assert_eq!(model.page.offset, 496);
        assert_eq!(model.page.entries.len(), 5);
        assert_eq!(model.page.entries[4].name, "entry500");
    }

    #[test]
    fn sorts_by_name_size_and_modification_date() {
        let browser = ShuffledBrowser::new(500 + 1);
        let mut model = Model::new(TaskIdentifier::new(1), FileBrowserMode::Browse);
        model.navigate(&browser, "/").unwrap();
        assert_eq!(model.page.entries[0].name, "entry000");
        model.set_sort(&browser, Sort::Size).unwrap();
        assert_eq!(model.page.entries[0].size, 0);
        model.set_sort(&browser, Sort::Modification).unwrap();
        assert_eq!(
            model.page.entries[0].modification,
            file_system::Time::new(0)
        );
        model.set_sort(&browser, Sort::Name).unwrap();
        assert_eq!(model.page.entries[0].name, "entry000");
    }

    #[test]
    fn creates_new_folders_and_rejects_invalid_or_existing_names() {
        let browser = ShuffledBrowser::new(41);
        let mut model = Model::new(TaskIdentifier::new(1), FileBrowserMode::Browse);
        model.navigate(&browser, "/").unwrap();
        model.page_after(&browser, PAGE_SIZE - 1).unwrap();
        model.new_folder(&browser, "new").unwrap();
        assert_eq!(browser.created.borrow().as_slice(), ["/new"]);
        assert_eq!(model.page.offset, PAGE_SIZE, "the page stays in place");
        assert_eq!(
            model.new_folder(&browser, "bad/name"),
            Err(io_error::Kind::InvalidPath)
        );
        assert_eq!(
            model.new_folder(&browser, "bad\nname"),
            Err(io_error::Kind::InvalidPath)
        );
        assert_eq!(
            model.new_folder(&browser, "existing"),
            Err(io_error::Kind::AlreadyExists)
        );
    }

    #[test]
    fn a_new_folder_that_sorts_first_appears_on_the_first_page() {
        let browser = ShuffledBrowser::new(41);
        let mut model = Model::new(TaskIdentifier::new(1), FileBrowserMode::Browse);
        model.navigate(&browser, "/").unwrap();
        model.new_folder(&browser, "aaa").unwrap();
        assert_eq!(model.page.offset, 0);
        assert_eq!(names(&model).first().map(String::as_str), Some("aaa"));
    }
}
