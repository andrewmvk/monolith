//! An SFTP server backed by a temporary directory, for tests.
//!
//! Paths the client sees are absolute and live below the temporary directory.
//! Symlinks and permission bits are simulated by the server so that tests
//! behave the same on every platform.
use russh_sftp::protocol::{
    Attrs, Data, File, FileAttributes, Handle, Name, OpenFlags, Packet, Status,
    StatusCode, Version,
};
use russh_sftp::server::{Handler, StatusReply};
use std::collections::{HashMap, HashSet};
use std::io::SeekFrom;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

pub const CWD: &str = "/srv/minecraft";
const MAX_READ_LEN: usize = 256 * 1024;
const MAX_SYMLINK_DEPTH: usize = 16;
const TYPE_DIR: u32 = 0o040000;
const TYPE_FILE: u32 = 0o100000;
const TYPE_LINK: u32 = 0o120000;

pub struct SftpFsState {
    pub root: PathBuf,
    pub advertise_posix_rename: bool,
    pub fail_writes: AtomicBool,
    pub missing_is_failure: AtomicBool,
    pub posix_renames: AtomicUsize,
    /// Files open for writing right now, and the most there have been at once.
    pub open_writes: AtomicUsize,
    pub most_open_writes: AtomicUsize,
    requests: parking_lot::Mutex<HashMap<&'static str, usize>>,
    modes: parking_lot::Mutex<HashMap<String, u32>>,
    symlinks: parking_lot::Mutex<HashMap<String, String>>,
    denied: parking_lot::Mutex<HashSet<String>>,
    unreadable: parking_lot::Mutex<HashSet<String>>,
}

impl SftpFsState {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            advertise_posix_rename: true,
            fail_writes: AtomicBool::new(false),
            missing_is_failure: AtomicBool::new(false),
            posix_renames: AtomicUsize::new(0),
            open_writes: AtomicUsize::new(0),
            most_open_writes: AtomicUsize::new(0),
            requests: parking_lot::Mutex::default(),
            modes: parking_lot::Mutex::default(),
            symlinks: parking_lot::Mutex::default(),
            denied: parking_lot::Mutex::default(),
            unreadable: parking_lot::Mutex::default(),
        }
    }

    /// Makes the host answer a request about a missing path with a plain
    /// failure, as some hosts do, instead of "no such file".
    pub fn answer_missing_with_failure(&self) {
        self.missing_is_failure.store(true, Ordering::SeqCst);
    }

    fn map_lookup(&self, error: std::io::Error) -> StatusReply {
        if error.kind() == std::io::ErrorKind::NotFound
            && self.missing_is_failure.load(Ordering::SeqCst)
        {
            StatusCode::Failure.with_message("failure")
        } else {
            map_io(error)
        }
    }

    fn count(&self, request: &'static str) {
        *self.requests.lock().entry(request).or_default() += 1;
    }

    /// How many requests of this kind the server has answered, by name:
    /// `open`, `close`, `write`, `lstat`, `stat`, `realpath`, `mkdir`,
    /// `rename`, `posix-rename`, `opendir` and so on.
    pub fn requests(&self, request: &str) -> usize {
        self.requests.lock().get(request).copied().unwrap_or(0)
    }

    /// How many requests the server has answered in all.
    pub fn total_requests(&self) -> usize {
        self.requests.lock().values().sum()
    }

    pub fn reset_requests(&self) {
        self.requests.lock().clear();
        self.most_open_writes
            .store(self.open_writes.load(Ordering::SeqCst), Ordering::SeqCst);
    }

    pub fn host_path(&self, virtual_path: &str) -> PathBuf {
        self.root.join(virtual_path.trim_start_matches('/'))
    }

    pub fn add_symlink(&self, link: &str, target: &str) {
        self.symlinks
            .lock()
            .insert(link.to_owned(), target.to_owned());
    }

    pub fn deny(&self, path: &str) {
        self.denied.lock().insert(path.to_owned());
    }

    /// Makes the file refuse to be opened for reading, as a file the account
    /// may not read does.
    pub fn deny_read(&self, path: &str) {
        self.unreadable.lock().insert(path.to_owned());
    }

    pub fn set_mode(&self, path: &str, mode: u32) {
        self.modes.lock().insert(path.to_owned(), mode);
    }

    pub fn mode(&self, path: &str) -> Option<u32> {
        self.modes.lock().get(path).copied()
    }

    fn normalize(&self, path: &str) -> String {
        let absolute = if path.starts_with('/') {
            path.to_owned()
        } else {
            format!("{CWD}/{path}")
        };
        let mut parts: Vec<&str> = Vec::new();
        for part in absolute.split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    parts.pop();
                }
                part => parts.push(part),
            }
        }
        format!("/{}", parts.join("/"))
    }

    /// Expands the symlinks along `path`, including the last component only
    /// when `follow_last` is set.
    fn resolve(&self, path: &str, follow_last: bool) -> String {
        let mut current = self.normalize(path);
        'restart: for _ in 0..MAX_SYMLINK_DEPTH {
            let parts: Vec<String> = current
                .split('/')
                .filter(|part| !part.is_empty())
                .map(str::to_owned)
                .collect();
            let mut built = String::new();
            for (index, part) in parts.iter().enumerate() {
                let parent = if built.is_empty() { "/" } else { &built };
                let candidate = if parent == "/" {
                    format!("/{part}")
                } else {
                    format!("{parent}/{part}")
                };
                let is_last = index + 1 == parts.len();
                let target = self.symlinks.lock().get(&candidate).cloned();
                match target {
                    Some(target) if !is_last || follow_last => {
                        let target = if target.starts_with('/') {
                            target
                        } else {
                            format!("{parent}/{target}")
                        };
                        let rest = parts[index + 1..].join("/");
                        let joined = if rest.is_empty() {
                            target
                        } else {
                            format!("{target}/{rest}")
                        };
                        current = self.normalize(&joined);
                        continue 'restart;
                    }
                    _ => built = candidate,
                }
            }
            return current;
        }
        current
    }

    fn is_symlink(&self, path: &str) -> bool {
        self.symlinks.lock().contains_key(path)
    }

    fn attributes(
        &self,
        virtual_path: &str,
        metadata: &std::fs::Metadata,
    ) -> FileAttributes {
        let default_mode = if metadata.is_dir() { 0o755 } else { 0o644 };
        let mode = self.mode(virtual_path).unwrap_or(default_mode);
        let kind = if metadata.is_dir() {
            TYPE_DIR
        } else {
            TYPE_FILE
        };
        let mtime = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |duration| duration.as_secs() as u32);
        FileAttributes {
            size: Some(metadata.len()),
            permissions: Some(kind | mode),
            mtime: Some(mtime),
            atime: Some(mtime),
            ..FileAttributes::empty()
        }
    }

    fn link_attributes(&self, target: &str) -> FileAttributes {
        FileAttributes {
            size: Some(target.len() as u64),
            permissions: Some(TYPE_LINK | 0o777),
            mtime: Some(0),
            atime: Some(0),
            ..FileAttributes::empty()
        }
    }

    fn describe(
        &self,
        virtual_path: &str,
        follow: bool,
    ) -> Result<FileAttributes, StatusReply> {
        let resolved = self.resolve(virtual_path, follow);
        if !follow && self.is_symlink(&resolved) {
            let target = self
                .symlinks
                .lock()
                .get(&resolved)
                .cloned()
                .unwrap_or_default();
            return Ok(self.link_attributes(&target));
        }
        let metadata = std::fs::metadata(self.host_path(&resolved))
            .map_err(|error| self.map_lookup(error))?;
        Ok(self.attributes(&resolved, &metadata))
    }
}

fn status(code: StatusCode) -> StatusReply {
    StatusReply::new(code)
}

fn map_io(error: std::io::Error) -> StatusReply {
    match error.kind() {
        std::io::ErrorKind::NotFound => status(StatusCode::NoSuchFile),
        std::io::ErrorKind::PermissionDenied => {
            status(StatusCode::PermissionDenied)
        }
        std::io::ErrorKind::AlreadyExists => {
            StatusCode::Failure.with_message("File exists")
        }
        _ => StatusCode::Failure.with_message(error.to_string()),
    }
}

fn ok(id: u32) -> Status {
    Status {
        id,
        status_code: StatusCode::Ok,
        error_message: "Ok".to_owned(),
        language_tag: "en-US".to_owned(),
    }
}

fn read_strings(mut data: &[u8], count: usize) -> Option<Vec<String>> {
    let mut strings = Vec::new();
    for _ in 0..count {
        let length =
            u32::from_be_bytes(data.get(..4)?.try_into().ok()?) as usize;
        let bytes = data.get(4..4 + length)?;
        strings.push(String::from_utf8(bytes.to_vec()).ok()?);
        data = &data[4 + length..];
    }
    Some(strings)
}

enum Open {
    File {
        file: tokio::fs::File,
        path: String,
        writing: bool,
    },
    Directory {
        entries: Vec<File>,
        sent: bool,
    },
}

pub struct SftpFsHandler {
    state: Arc<SftpFsState>,
    handles: HashMap<String, Open>,
    next_handle: u64,
}

impl SftpFsHandler {
    pub fn new(state: Arc<SftpFsState>) -> Self {
        Self {
            state,
            handles: HashMap::new(),
            next_handle: 0,
        }
    }

    fn new_handle(&mut self, open: Open) -> String {
        self.next_handle += 1;
        let handle = format!("h{}", self.next_handle);
        self.handles.insert(handle.clone(), open);
        handle
    }

    fn check_denied(&self, path: &str) -> Result<(), StatusReply> {
        if self.state.denied.lock().contains(path) {
            Err(status(StatusCode::PermissionDenied))
        } else {
            Ok(())
        }
    }
}

impl Handler for SftpFsHandler {
    type Error = StatusReply;

    fn unimplemented(&self) -> Self::Error {
        status(StatusCode::OpUnsupported)
    }

    async fn init(
        &mut self,
        _version: u32,
        _extensions: HashMap<String, String>,
    ) -> Result<Version, Self::Error> {
        let mut version = Version::new();
        if self.state.advertise_posix_rename {
            version
                .extensions
                .insert("posix-rename@openssh.com".to_owned(), "1".to_owned());
        }
        Ok(version)
    }

    async fn open(
        &mut self,
        id: u32,
        filename: String,
        pflags: OpenFlags,
        attrs: FileAttributes,
    ) -> Result<Handle, Self::Error> {
        self.state.count("open");
        let path = self.state.resolve(&filename, true);
        let writes = pflags.contains(OpenFlags::WRITE);
        if writes {
            self.check_denied(&path)?;
        } else if self.state.unreadable.lock().contains(&path) {
            return Err(status(StatusCode::PermissionDenied));
        }
        let existed = self.state.host_path(&path).exists();
        let options =
            tokio::fs::OpenOptions::from(std::fs::OpenOptions::from(pflags));
        let file = options
            .open(self.state.host_path(&path))
            .await
            .map_err(map_io)?;
        if !existed && let Some(permissions) = attrs.permissions {
            self.state.set_mode(&path, permissions & 0o7777);
        }
        if writes {
            let open =
                self.state.open_writes.fetch_add(1, Ordering::SeqCst) + 1;
            self.state
                .most_open_writes
                .fetch_max(open, Ordering::SeqCst);
        }
        Ok(Handle {
            id,
            handle: self.new_handle(Open::File {
                file,
                path,
                writing: writes,
            }),
        })
    }

    async fn close(
        &mut self,
        id: u32,
        handle: String,
    ) -> Result<Status, Self::Error> {
        self.state.count("close");
        if let Some(Open::File {
            mut file, writing, ..
        }) = self.handles.remove(&handle)
        {
            let _ = file.flush().await;
            if writing {
                self.state.open_writes.fetch_sub(1, Ordering::SeqCst);
            }
        }
        Ok(ok(id))
    }

    async fn read(
        &mut self,
        id: u32,
        handle: String,
        offset: u64,
        len: u32,
    ) -> Result<Data, Self::Error> {
        self.state.count("read");
        let Some(Open::File { file, .. }) = self.handles.get_mut(&handle)
        else {
            return Err(status(StatusCode::Failure));
        };
        file.seek(SeekFrom::Start(offset)).await.map_err(map_io)?;
        let mut buffer = vec![0u8; (len as usize).min(MAX_READ_LEN)];
        let read = file.read(&mut buffer).await.map_err(map_io)?;
        if read == 0 {
            return Err(status(StatusCode::Eof));
        }
        buffer.truncate(read);
        Ok(Data { id, data: buffer })
    }

    async fn write(
        &mut self,
        id: u32,
        handle: String,
        offset: u64,
        data: Vec<u8>,
    ) -> Result<Status, Self::Error> {
        self.state.count("write");
        if self.state.fail_writes.load(Ordering::SeqCst) {
            return Err(
                StatusCode::Failure.with_message("No space left on device")
            );
        }
        let Some(Open::File { file, .. }) = self.handles.get_mut(&handle)
        else {
            return Err(status(StatusCode::Failure));
        };
        file.seek(SeekFrom::Start(offset)).await.map_err(map_io)?;
        file.write_all(&data).await.map_err(map_io)?;
        Ok(ok(id))
    }

    async fn lstat(
        &mut self,
        id: u32,
        path: String,
    ) -> Result<Attrs, Self::Error> {
        self.state.count("lstat");
        Ok(Attrs {
            id,
            attrs: self.state.describe(&path, false)?,
        })
    }

    async fn stat(
        &mut self,
        id: u32,
        path: String,
    ) -> Result<Attrs, Self::Error> {
        self.state.count("stat");
        Ok(Attrs {
            id,
            attrs: self.state.describe(&path, true)?,
        })
    }

    async fn fstat(
        &mut self,
        id: u32,
        handle: String,
    ) -> Result<Attrs, Self::Error> {
        self.state.count("fstat");
        let Some(Open::File { file, path, .. }) = self.handles.get(&handle)
        else {
            return Err(status(StatusCode::Failure));
        };
        let metadata = file.metadata().await.map_err(map_io)?;
        Ok(Attrs {
            id,
            attrs: self.state.attributes(path, &metadata),
        })
    }

    async fn setstat(
        &mut self,
        id: u32,
        path: String,
        attrs: FileAttributes,
    ) -> Result<Status, Self::Error> {
        self.state.count("setstat");
        let path = self.state.resolve(&path, true);
        if let Some(permissions) = attrs.permissions {
            self.state.set_mode(&path, permissions & 0o7777);
        }
        Ok(ok(id))
    }

    async fn fsetstat(
        &mut self,
        id: u32,
        handle: String,
        attrs: FileAttributes,
    ) -> Result<Status, Self::Error> {
        self.state.count("fsetstat");
        if let (Some(Open::File { path, .. }), Some(permissions)) =
            (self.handles.get(&handle), attrs.permissions)
        {
            self.state.set_mode(path, permissions & 0o7777);
        }
        Ok(ok(id))
    }

    async fn opendir(
        &mut self,
        id: u32,
        path: String,
    ) -> Result<Handle, Self::Error> {
        self.state.count("opendir");
        let directory = self.state.resolve(&path, true);
        let host = self.state.host_path(&directory);
        let metadata = std::fs::metadata(&host)
            .map_err(|error| self.state.map_lookup(error))?;
        if !metadata.is_dir() {
            return Err(StatusCode::Failure.with_message("Not a directory"));
        }

        let mut entries = Vec::new();
        for entry in std::fs::read_dir(&host).map_err(map_io)? {
            let entry = entry.map_err(map_io)?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let child = if directory == "/" {
                format!("/{name}")
            } else {
                format!("{directory}/{name}")
            };
            let attributes = self
                .state
                .attributes(&child, &entry.metadata().map_err(map_io)?);
            entries.push(File::new(name, attributes));
        }
        for (link, target) in self.state.symlinks.lock().iter() {
            let (parent, name) = link.rsplit_once('/').unwrap_or(("", link));
            let parent = if parent.is_empty() { "/" } else { parent };
            if parent == directory {
                entries
                    .push(File::new(name, self.state.link_attributes(target)));
            }
        }
        Ok(Handle {
            id,
            handle: self.new_handle(Open::Directory {
                entries,
                sent: false,
            }),
        })
    }

    async fn readdir(
        &mut self,
        id: u32,
        handle: String,
    ) -> Result<Name, Self::Error> {
        self.state.count("readdir");
        let Some(Open::Directory { entries, sent }) =
            self.handles.get_mut(&handle)
        else {
            return Err(status(StatusCode::Failure));
        };
        if *sent {
            return Err(status(StatusCode::Eof));
        }
        *sent = true;
        Ok(Name {
            id,
            files: std::mem::take(entries),
        })
    }

    async fn remove(
        &mut self,
        id: u32,
        filename: String,
    ) -> Result<Status, Self::Error> {
        self.state.count("remove");
        let path = self.state.resolve(&filename, false);
        self.check_denied(&path)?;
        if self.state.symlinks.lock().remove(&path).is_some() {
            return Ok(ok(id));
        }
        std::fs::remove_file(self.state.host_path(&path)).map_err(map_io)?;
        self.state.modes.lock().remove(&path);
        Ok(ok(id))
    }

    async fn mkdir(
        &mut self,
        id: u32,
        path: String,
        _attrs: FileAttributes,
    ) -> Result<Status, Self::Error> {
        self.state.count("mkdir");
        let path = self.state.resolve(&path, false);
        self.check_denied(&path)?;
        std::fs::create_dir(self.state.host_path(&path)).map_err(map_io)?;
        Ok(ok(id))
    }

    async fn rmdir(
        &mut self,
        id: u32,
        path: String,
    ) -> Result<Status, Self::Error> {
        self.state.count("rmdir");
        let path = self.state.resolve(&path, false);
        self.check_denied(&path)?;
        std::fs::remove_dir(self.state.host_path(&path)).map_err(|error| {
            if std::fs::read_dir(self.state.host_path(&path))
                .is_ok_and(|mut entries| entries.next().is_some())
            {
                StatusCode::Failure.with_message("Directory not empty")
            } else {
                map_io(error)
            }
        })?;
        Ok(ok(id))
    }

    async fn realpath(
        &mut self,
        id: u32,
        path: String,
    ) -> Result<Name, Self::Error> {
        self.state.count("realpath");
        let resolved = self.state.resolve(&path, true);
        std::fs::metadata(self.state.host_path(&resolved))
            .map_err(|error| self.state.map_lookup(error))?;
        Ok(Name {
            id,
            files: vec![File::dummy(resolved)],
        })
    }

    async fn rename(
        &mut self,
        id: u32,
        oldpath: String,
        newpath: String,
    ) -> Result<Status, Self::Error> {
        self.state.count("rename");
        let old = self.state.resolve(&oldpath, false);
        let new = self.state.resolve(&newpath, false);
        self.check_denied(&old)?;
        self.check_denied(&new)?;
        if self.state.host_path(&new).exists() {
            return Err(StatusCode::Failure.with_message("File exists"));
        }
        self.move_path(&old, &new)?;
        Ok(ok(id))
    }

    async fn readlink(
        &mut self,
        id: u32,
        path: String,
    ) -> Result<Name, Self::Error> {
        self.state.count("readlink");
        let path = self.state.resolve(&path, false);
        let target = self
            .state
            .symlinks
            .lock()
            .get(&path)
            .cloned()
            .ok_or_else(|| status(StatusCode::NoSuchFile))?;
        Ok(Name {
            id,
            files: vec![File::dummy(target)],
        })
    }

    async fn extended(
        &mut self,
        id: u32,
        request: String,
        data: Vec<u8>,
    ) -> Result<Packet, Self::Error> {
        match request.as_str() {
            "posix-rename@openssh.com" if self.state.advertise_posix_rename => {
                let paths = read_strings(&data, 2)
                    .ok_or_else(|| status(StatusCode::BadMessage))?;
                let old = self.state.resolve(&paths[0], false);
                let new = self.state.resolve(&paths[1], false);
                self.check_denied(&old)?;
                self.check_denied(&new)?;
                self.move_path(&old, &new)?;
                self.state.posix_renames.fetch_add(1, Ordering::SeqCst);
                self.state.count("posix-rename");
                Ok(Packet::Status(ok(id)))
            }
            _ => Err(status(StatusCode::OpUnsupported)),
        }
    }
}

impl SftpFsHandler {
    fn move_path(&self, old: &str, new: &str) -> Result<(), StatusReply> {
        std::fs::rename(self.state.host_path(old), self.state.host_path(new))
            .map_err(map_io)?;
        let mut modes = self.state.modes.lock();
        if let Some(mode) = modes.remove(old) {
            modes.insert(new.to_owned(), mode);
        }
        Ok(())
    }
}
