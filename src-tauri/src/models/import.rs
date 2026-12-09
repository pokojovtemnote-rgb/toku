use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use uuid::Uuid;

use super::{is_gguf, is_mmproj, split_name, LocalModel};
use crate::error::{AppError, AppResult};
use crate::gguf;

pub fn import_paths(paths: &[PathBuf], mmproj: Option<&Path>) -> AppResult<Vec<LocalModel>> {
    let explicit = mmproj.map(canonical_file).transpose()?;
    let mut discovered = BTreeSet::new();
    let mut direct = BTreeSet::new();
    for path in paths {
        if path.is_file() {
            direct.insert(path.clone());
        } else {
            collect(path, 3, &mut discovered)?;
        }
    }
    let mut seen = HashSet::new();
    let mut groups = HashSet::new();
    let mut missing_shards = None;
    let mut models = Vec::new();
    for candidate in direct.iter().chain(discovered.difference(&direct)) {
        let filename = candidate
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        if !is_gguf(filename) || is_mmproj(filename) {
            continue;
        }
        let dir = candidate.parent().unwrap_or_else(|| Path::new("."));
        let dir = if dir.as_os_str().is_empty() {
            Path::new(".")
        } else {
            dir
        };
        let (base, paths) = if let Some((base, index, count)) = split_name(filename) {
            let directory = dir.canonicalize().map_err(file_error)?;
            if !groups.insert((directory, base, count)) {
                continue;
            }
            let extension = &filename[filename.len() - 5..];
            let paths = match shard_paths(dir, base, index, count, extension) {
                Ok(paths) => paths,
                Err(error) if !direct.contains(candidate) => {
                    missing_shards = Some(error);
                    continue;
                }
                Err(error) => return Err(error),
            };
            (base, paths)
        } else {
            (
                &filename[..filename.len() - 5],
                vec![canonical_file(candidate)?],
            )
        };
        let path = paths[0].clone();
        if !seen.insert(path.clone()) {
            continue;
        }
        let metadata = gguf::inspect(&path)?;
        if metadata
            .split_count
            .is_some_and(|count| count > 0 && count as usize != paths.len())
            || metadata.split_index.is_some_and(|index| index != 0)
        {
            let error = incomplete(base);
            if direct.contains(candidate) {
                return Err(error);
            }
            missing_shards = Some(error);
            continue;
        }
        let size_bytes = paths.iter().try_fold(0u64, |sum, path| {
            sum.checked_add(fs::metadata(path).map_err(file_error)?.len())
                .ok_or_else(|| file_error("Суммарный размер шардов слишком велик"))
        })?;
        let mmproj_path = match &explicit {
            Some(path) => Some(path.clone()),
            None => find_projector(dir, base)?,
        };
        models.push(LocalModel {
            id: Uuid::new_v4().simple().to_string(),
            name: metadata.name.clone().unwrap_or_else(|| base.into()),
            architecture: metadata.architecture.clone(),
            quantization: metadata.quantization.clone(),
            size_bytes,
            path,
            split_paths: if paths.len() > 1 { paths } else { Vec::new() },
            mmproj_path,
            source: "local".into(),
            source_repo: None,
            status: "ready".into(),
            metadata,
            created_at_ms: std::time::UNIX_EPOCH
                .elapsed()
                .map_or(0, |time| time.as_millis() as u64),
        });
    }
    if let (true, Some(error)) = (models.is_empty(), missing_shards) {
        return Err(error);
    }
    Ok(models)
}

fn shard_paths(
    dir: &Path,
    base: &str,
    index: u32,
    count: u32,
    extension: &str,
) -> AppResult<Vec<PathBuf>> {
    if !(1..=count).contains(&index) {
        return Err(incomplete(base));
    }
    let paths = (1..=count)
        .map(|index| {
            canonical_file(&dir.join(format!("{base}-{index:05}-of-{count:05}{extension}")))
                .map_err(|_| incomplete(base))
        })
        .collect::<AppResult<Vec<_>>>()?;
    if paths.iter().collect::<HashSet<_>>().len() != paths.len() {
        return Err(incomplete(base));
    }
    Ok(paths)
}

fn find_projector(dir: &Path, base: &str) -> AppResult<Option<PathBuf>> {
    let mut projectors = Vec::new();
    for entry in fs::read_dir(dir).map_err(file_error)? {
        let entry = entry.map_err(file_error)?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if is_gguf(&name) && is_mmproj(&name) && entry.path().is_file() {
            projectors.push(entry.path());
        }
    }
    projectors.sort();
    let matching = projectors.iter().find(|path| {
        path.file_stem().is_some_and(|stem| {
            let name = stem.to_string_lossy();
            name[6..]
                .trim_start_matches(['-', '_'])
                .eq_ignore_ascii_case(base)
        })
    });
    matching
        .or_else(|| (projectors.len() == 1).then(|| &projectors[0]))
        .map(|path| canonical_file(path))
        .transpose()
}

fn collect(path: &Path, depth: u8, found: &mut BTreeSet<PathBuf>) -> AppResult<()> {
    if path.is_file() {
        found.insert(path.to_path_buf());
    } else if path.is_dir() {
        for entry in fs::read_dir(path).map_err(file_error)? {
            let entry = entry.map_err(file_error)?;
            let ty = entry.file_type().map_err(file_error)?;
            if ty.is_file() || (ty.is_symlink() && entry.path().is_file()) {
                found.insert(entry.path());
            } else if ty.is_dir() && depth > 0 {
                collect(&entry.path(), depth - 1, found)?;
            }
        }
    } else {
        return Err(file_error(format!("Файл не найден: {}", path.display())));
    }
    Ok(())
}

fn canonical_file(path: &Path) -> AppResult<PathBuf> {
    let path = path.canonicalize().map_err(file_error)?;
    if !path.is_file() || path.to_str().is_none() {
        return Err(file_error(format!(
            "Недопустимый путь к файлу: {}",
            path.display()
        )));
    }
    Ok(path)
}

fn incomplete(base: &str) -> AppError {
    AppError {
        code: "gguf_incomplete",
        message: format!(
            "Неполный набор шардов GGUF для «{base}». Поместите все шарды в одну папку."
        ),
        retryable: true,
    }
}

fn file_error(error: impl ToString) -> AppError {
    AppError {
        code: "gguf_invalid",
        message: error.to_string(),
        retryable: false,
    }
}
