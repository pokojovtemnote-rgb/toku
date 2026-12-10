use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use cap_fs_ext::{DirExt, FollowSymlinks, MetadataExt, OpenOptionsFollowExt};
use cap_std::fs::{Dir, File, OpenOptions};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::error::{AppError, AppResult};

const FILE_LIMIT: u64 = 512 * 1024;
const EDIT_LIMIT: usize = 64 * 1024;
const OUTPUT_LIMIT: usize = 16 * 1024;

pub(super) fn err(message: &str) -> AppError {
    AppError::new("workspace_path", message, false)
}

fn io_error(_: io::Error) -> AppError {
    err("Cannot access this workspace path")
}

pub(crate) struct Workspace {
    ancestry: Vec<Dir>,
    path: PathBuf,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Identity(u64, u64);

fn identity(metadata: &cap_std::fs::Metadata) -> Identity {
    Identity(metadata.dev(), metadata.ino())
}

fn allowed(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.eq_ignore_ascii_case(".git")
        && !name.to_ascii_lowercase().starts_with(".toku-edit-")
        && !name.ends_with(['.', ' '])
        && !name.contains([':', '/', '\\', '~', '*', '?', '<', '>', '|', '"'])
        && !name.chars().any(char::is_control)
        && !matches!(
            stem.as_str(),
            "CON" | "NUL" | "PRN" | "AUX" | "CONIN$" | "CONOUT$"
        )
        && !((stem.starts_with("COM") || stem.starts_with("LPT")) && stem.chars().count() == 4)
}

fn relative(path: &str) -> AppResult<Vec<&str>> {
    let parts: Vec<_> = path.split(['/', '\\']).collect();
    if path.len() > 2048 || parts.len() > 32 || !parts.iter().all(|part| allowed(part)) {
        return Err(err(
            "Use a relative workspace path without symlinks, parent components, or .git",
        ));
    }
    Ok(parts)
}

fn descend(dir: &Dir, name: &str) -> AppResult<Dir> {
    let metadata = dir.symlink_metadata(name).map_err(io_error)?;
    if !metadata.is_dir() || reparse(&metadata) {
        return Err(err("Directory links and reparse points are not allowed"));
    }
    let child = dir.open_dir_nofollow(name).map_err(io_error)?;
    let opened = child.dir_metadata().map_err(io_error)?;
    if reparse(&opened) || identity(&metadata) != identity(&opened) {
        return Err(err("The directory changed while it was being opened"));
    }
    Ok(child)
}

#[cfg(windows)]
fn reparse(metadata: &cap_std::fs::Metadata) -> bool {
    use cap_std::fs::MetadataExt;
    metadata.file_attributes() & 0x400 != 0
}

#[cfg(not(windows))]
fn reparse(metadata: &cap_std::fs::Metadata) -> bool {
    metadata.is_symlink()
}

impl Workspace {
    pub(crate) fn open(path: &Path) -> AppResult<Self> {
        if !path.is_absolute() {
            return Err(err("Select an absolute workspace directory"));
        }
        let mut base = std::path::PathBuf::new();
        let mut components = path.components().peekable();
        while matches!(
            components.peek(),
            Some(Component::Prefix(_) | Component::RootDir)
        ) {
            base.push(components.next().unwrap().as_os_str());
        }
        let dir = Dir::open_ambient_dir(base, cap_std::ambient_authority()).map_err(io_error)?;
        let mut ancestry = vec![dir];
        for component in components {
            let Component::Normal(name) = component else {
                return Err(err("Select a directory without parent components"));
            };
            let name = name
                .to_str()
                .filter(|name| allowed(name))
                .ok_or_else(|| err("Invalid workspace directory"))?;
            ancestry.push(descend(ancestry.last().unwrap(), name)?);
        }
        Ok(Self {
            ancestry,
            path: path.into(),
        })
    }

    fn root(&self) -> &Dir {
        self.ancestry.last().unwrap()
    }

    pub(super) fn identity(&self) -> AppResult<Identity> {
        Ok(identity(&self.root().dir_metadata().map_err(io_error)?))
    }

    fn verify_location(&self, parts: &[&str], target: &Dir) -> AppResult<()> {
        let current = Self::open(&self.path)?;
        if self.identity()? != current.identity()? {
            return Err(err("The selected workspace directory changed"));
        }
        let chain = current.directories(parts)?;
        if identity(&chain.last().unwrap().dir_metadata().map_err(io_error)?)
            != identity(&target.dir_metadata().map_err(io_error)?)
        {
            return Err(err("The workspace path changed"));
        }
        Ok(())
    }

    fn parent(&self, path: &str) -> AppResult<(Vec<Dir>, String)> {
        let mut parts = relative(path)?;
        let name = parts.pop().unwrap().to_owned();
        let chain = self.directories(&parts)?;
        self.verify_location(&parts, chain.last().unwrap())?;
        Ok((chain, name))
    }

    // Keep ancestor handles alive, including on Windows where they deny deleting
    // or replacing these directories during a handle-relative operation.
    fn directories(&self, parts: &[&str]) -> AppResult<Vec<Dir>> {
        let mut chain = vec![self.root().try_clone().map_err(io_error)?];
        for part in parts {
            chain.push(descend(chain.last().unwrap(), part)?);
        }
        Ok(chain)
    }

    pub(crate) fn list(&self, path: &str) -> AppResult<Value> {
        let parts = if matches!(path, "" | ".") {
            Vec::new()
        } else {
            relative(path)?
        };
        let chain = self.directories(&parts)?;
        let dir = chain.last().unwrap();
        self.verify_location(&parts, dir)?;
        let mut entries = Vec::new();
        let mut truncated = false;
        for (index, entry) in dir.entries().map_err(io_error)?.enumerate() {
            if index >= 512 || entries.len() >= 200 {
                truncated = true;
                break;
            }
            let entry = entry.map_err(io_error)?;
            let name = entry.file_name();
            let Some(name) = name.to_str().filter(|name| allowed(name)) else {
                continue;
            };
            let metadata = dir.symlink_metadata(name).map_err(io_error)?;
            if reparse(&metadata) {
                continue;
            }
            let kind = if metadata.is_dir() {
                "directory"
            } else if metadata.is_file() {
                "file"
            } else {
                continue;
            };
            entries.push((name.to_owned(), kind));
        }
        entries.sort_unstable();
        let entries: Vec<_> = entries
            .into_iter()
            .map(|(name, kind)| json!({"name":name,"kind":kind}))
            .collect();
        Ok(json!({"path":path, "entries":entries, "truncated":truncated}))
    }

    pub(crate) fn read(&self, path: &str, start: usize, end: usize) -> AppResult<Value> {
        if start == 0 || end < start || end - start >= 500 {
            return Err(err(
                "Specify an inclusive range of up to 500 lines, starting at line 1",
            ));
        }
        let (chain, name) = self.parent(path)?;
        let contents = text(&chain[chain.len() - 1], &name)?;
        let mut lines = Vec::new();
        let mut remaining = OUTPUT_LIMIT;
        let mut truncated = false;
        for (index, line) in contents.lines().enumerate().take(end).skip(start - 1) {
            if remaining == 0 {
                truncated = true;
                break;
            }
            let excerpt = bound(line, remaining.min(4096));
            remaining = remaining.saturating_sub(excerpt.len() + 1);
            truncated |= excerpt.len() != line.len();
            lines.push(json!({"number":index+1,"text":excerpt}));
        }
        Ok(json!({"path":path,"lines":lines,"truncated":truncated}))
    }

    pub(crate) fn search(&self, path: &str, query: &str) -> AppResult<Value> {
        if query.is_empty() || query.len() > 512 {
            return Err(err("Search text must be between 1 and 512 bytes"));
        }
        let (chain, name) = self.parent(path)?;
        let contents = text(chain.last().unwrap(), &name)?;
        let mut matches = Vec::new();
        let mut remaining = OUTPUT_LIMIT;
        let mut truncated = false;
        for (index, line) in contents
            .lines()
            .enumerate()
            .filter(|(_, line)| line.contains(query))
        {
            if matches.len() >= 100 || remaining == 0 {
                truncated = true;
                break;
            }
            let excerpt = bound(line, remaining.min(1024));
            remaining = remaining.saturating_sub(excerpt.len() + 1);
            truncated |= excerpt.len() != line.len();
            matches.push(json!({"number":index+1,"text":excerpt}));
        }
        Ok(json!({"path":path,"matches":matches,"truncated":truncated}))
    }

    pub(crate) fn propose(&self, path: &str, contents: &str) -> AppResult<Edit> {
        let (chain, name) = self.parent(path)?;
        let file = open_text(chain.last().unwrap(), &name)?;
        let original = identity(&file.metadata().map_err(io_error)?);
        let before = read_text(&file)?;
        if before.len() > EDIT_LIMIT
            || contents.len() > EDIT_LIMIT
            || before.lines().count() > 5000
            || contents.lines().count() > 5000
            || contents.contains('\0')
            || before == contents
        {
            return Err(err("An edit needs a change to an existing text file, with at most 64 KiB and 5000 lines"));
        }
        let diff = similar::TextDiff::configure()
            .deadline(Instant::now() + Duration::from_millis(150))
            .diff_lines(
                before.replace("\r\n", "\n").as_str(),
                contents.replace("\r\n", "\n").as_str(),
            )
            .unified_diff()
            .header(&format!("a/{path}"), &format!("b/{path}"))
            .to_string();
        Ok(Edit {
            id: Uuid::new_v4().to_string(),
            path: path.into(),
            diff,
            created: false,
            before,
            after: contents.into(),
            original: Some(original),
            applied: Mutex::new(None),
        })
    }

    pub(crate) fn create(&self, path: &str, contents: &str) -> AppResult<Edit> {
        let (chain, name) = self.parent(path)?;
        let dir = chain.last().unwrap();
        match dir.symlink_metadata(&name) {
            Ok(_) => return Err(file_exists()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return Err(err("Cannot access this workspace path")),
        }
        if contents.len() > EDIT_LIMIT || contents.lines().count() > 5000 || contents.contains('\0')
        {
            return Err(err(
                "A new file needs UTF-8 text with at most 64 KiB and 5000 lines",
            ));
        }
        let mut diff = similar::TextDiff::configure()
            .deadline(Instant::now() + Duration::from_millis(150))
            .diff_lines("", contents.replace("\r\n", "\n").as_str())
            .unified_diff()
            .header("/dev/null", &format!("b/{path}"))
            .to_string();
        if diff.is_empty() {
            diff = format!("--- /dev/null\n+++ b/{path}\n");
        }
        Ok(Edit {
            id: Uuid::new_v4().to_string(),
            path: path.into(),
            diff,
            created: true,
            before: String::new(),
            after: contents.into(),
            original: None,
            applied: Mutex::new(None),
        })
    }
}

fn open_text(dir: &Dir, name: &str) -> AppResult<File> {
    let metadata = dir.symlink_metadata(name).map_err(io_error)?;
    if !metadata.is_file() || reparse(&metadata) {
        return Err(err("Only regular files are allowed"));
    }
    let mut options = OpenOptions::new();
    options.read(true).follow(FollowSymlinks::No);
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = dir.open_with(name, &options).map_err(io_error)?;
    let opened = file.metadata().map_err(io_error)?;
    if !opened.is_file()
        || reparse(&opened)
        || opened.len() > FILE_LIMIT
        || opened.nlink() != 1
        || identity(&metadata) != identity(&opened)
    {
        return Err(err("Only regular files of up to 512 KiB are allowed"));
    }
    Ok(file)
}

fn read_text(file: &File) -> AppResult<String> {
    let mut bytes = Vec::new();
    file.take(FILE_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(io_error)?;
    if bytes.len() as u64 > FILE_LIMIT || bytes.contains(&0) {
        return Err(err("The file is not bounded UTF-8 text"));
    }
    String::from_utf8(bytes).map_err(|_| err("The file is not UTF-8 text"))
}

fn text(dir: &Dir, name: &str) -> AppResult<String> {
    read_text(&open_text(dir, name)?)
}

pub(crate) fn bound(text: &str, mut limit: usize) -> &str {
    limit = limit.min(text.len());
    while !text.is_char_boundary(limit) {
        limit -= 1;
    }
    &text[..limit]
}

pub(crate) struct Edit {
    pub id: String,
    pub path: String,
    pub diff: String,
    pub created: bool,
    before: String,
    after: String,
    original: Option<Identity>,
    applied: Mutex<Option<Identity>>,
}

fn conflict() -> AppError {
    AppError::new(
        "edit_conflict",
        "The file changed since the edit was prepared",
        false,
    )
}

fn file_exists() -> AppError {
    AppError::new(
        "file_exists",
        "A file or folder already exists at this path",
        false,
    )
}

impl Edit {
    pub fn apply(&self, workspace: &Workspace) -> AppResult<()> {
        let mut applied = self
            .applied
            .lock()
            .map_err(|_| AppError::internal("Edit lock is poisoned"))?;
        if applied.is_some() {
            return Err(conflict());
        }
        let identity = if self.created {
            self.create(workspace)?
        } else {
            self.replace(
                workspace,
                self.original
                    .ok_or_else(|| AppError::internal("Edit target is missing"))?,
                &self.before,
                &self.after,
            )?
        };
        *applied = Some(identity);
        Ok(())
    }

    pub fn rollback(&self, workspace: &Workspace) -> AppResult<()> {
        let mut applied = self
            .applied
            .lock()
            .map_err(|_| AppError::internal("Edit lock is poisoned"))?;
        let current = applied.ok_or_else(conflict)?;
        if self.created {
            self.remove(workspace, current)?;
        } else {
            self.replace(workspace, current, &self.after, &self.before)?;
        }
        *applied = None;
        Ok(())
    }

    fn create(&self, workspace: &Workspace) -> AppResult<Identity> {
        let (chain, name) = workspace.parent(&self.path)?;
        let dir = chain.last().unwrap();
        let mut parts = relative(&self.path)?;
        parts.pop();
        workspace
            .verify_location(&parts, dir)
            .map_err(|_| conflict())?;
        let mut options = OpenOptions::new();
        options
            .write(true)
            .create_new(true)
            .follow(FollowSymlinks::No);
        #[cfg(unix)]
        {
            use cap_std::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = dir.open_with(&name, &options).map_err(|error| {
            if error.kind() == io::ErrorKind::AlreadyExists {
                file_exists()
            } else {
                io_error(error)
            }
        })?;
        let result = (|| {
            file.write_all(self.after.as_bytes()).map_err(io_error)?;
            file.sync_all().map_err(io_error)?;
            Ok(identity(&file.metadata().map_err(io_error)?))
        })();
        if result.is_err() {
            drop(file);
            let _ = dir.remove_file(&name);
        }
        result
    }

    fn remove(&self, workspace: &Workspace, file_id: Identity) -> AppResult<()> {
        let (chain, name) = workspace.parent(&self.path)?;
        let dir = chain.last().unwrap();
        let mut parts = relative(&self.path)?;
        parts.pop();
        workspace
            .verify_location(&parts, dir)
            .map_err(|_| conflict())?;
        let current = open_text(dir, &name).map_err(|_| conflict())?;
        if identity(&current.metadata().map_err(io_error)?) != file_id
            || read_text(&current).map_err(|_| conflict())? != self.after
        {
            return Err(conflict());
        }
        drop(current);
        workspace
            .verify_location(&parts, dir)
            .map_err(|_| conflict())?;
        dir.remove_file(&name).map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                conflict()
            } else {
                io_error(error)
            }
        })?;
        Ok(())
    }

    fn replace(
        &self,
        workspace: &Workspace,
        file_id: Identity,
        expected: &str,
        replacement: &str,
    ) -> AppResult<Identity> {
        let (chain, name) = workspace.parent(&self.path)?;
        let dir = chain.last().unwrap();
        let mut parts = relative(&self.path)?;
        parts.pop();
        workspace
            .verify_location(&parts, dir)
            .map_err(|_| conflict())?;
        let current = open_text(dir, &name).map_err(|_| conflict())?;
        let metadata = current.metadata().map_err(io_error)?;
        if identity(&metadata) != file_id
            || read_text(&current).map_err(|_| conflict())? != expected
        {
            return Err(conflict());
        }
        let permissions = metadata.permissions();
        drop(current);
        let temporary = format!(".toku-edit-{}", Uuid::new_v4());
        let mut options = OpenOptions::new();
        options
            .write(true)
            .create_new(true)
            .follow(FollowSymlinks::No);
        #[cfg(unix)]
        {
            use cap_std::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = dir.open_with(&temporary, &options).map_err(io_error)?;
        let result = (|| {
            file.write_all(replacement.as_bytes()).map_err(io_error)?;
            file.set_permissions(permissions).map_err(io_error)?;
            file.sync_all().map_err(io_error)?;
            let replacement_id = identity(&file.metadata().map_err(io_error)?);
            drop(file);
            workspace
                .verify_location(&parts, dir)
                .map_err(|_| conflict())?;
            let current = open_text(dir, &name).map_err(|_| conflict())?;
            if identity(&current.metadata().map_err(io_error)?) != file_id
                || read_text(&current).map_err(|_| conflict())? != expected
            {
                return Err(conflict());
            }
            drop(current);
            let staged = open_text(dir, &temporary).map_err(|_| conflict())?;
            if identity(&staged.metadata().map_err(io_error)?) != replacement_id
                || read_text(&staged).map_err(|_| conflict())? != replacement
            {
                return Err(conflict());
            }
            drop(staged);
            dir.rename(&temporary, dir, &name).map_err(io_error)?;
            Ok(replacement_id)
        })();
        if result.is_err() {
            let _ = dir.remove_file(&temporary);
        }
        result
    }
}
