use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use super::failed;
use crate::error::AppResult;

pub(crate) fn relative_parts(value: &str) -> AppResult<Vec<&str>> {
    let parts: Vec<_> = value.split('/').collect();
    for part in &parts {
        let device = part
            .split('.')
            .next()
            .unwrap_or_default()
            .trim_end()
            .to_ascii_uppercase();
        let numbered_device = device
            .strip_prefix("COM")
            .or_else(|| device.strip_prefix("LPT"))
            .is_some_and(|suffix| {
                matches!(
                    suffix,
                    "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            });
        if part.is_empty()
            || part.ends_with(['.', ' '])
            || part.chars().any(|c| {
                c.is_control() || matches!(c, '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*')
            })
            || matches!(
                device.as_str(),
                "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
            )
            || numbered_device
        {
            return Err(failed(format!("Недопустимый путь загрузки: {value}")));
        }
    }
    Ok(parts)
}

pub(super) fn destination(root: &Path, repo: &str, name: &str, create: bool) -> AppResult<PathBuf> {
    let relative = crate::hf::repo_parts(repo)?
        .into_iter()
        .chain(relative_parts(name)?)
        .collect::<PathBuf>();
    let base = root
        .parent()
        .ok_or_else(|| failed("Не найден каталог приложения"))?
        .canonicalize()
        .map_err(failed)?;
    let mut directory = base.join("models");
    ensure_directory(&directory, create)?;
    let parts = relative
        .parent()
        .ok_or_else(|| failed("Не найден каталог модели"))?;
    for part in parts {
        directory.push(part);
        ensure_directory(&directory, create)?;
    }
    let path = directory.join(
        relative
            .file_name()
            .ok_or_else(|| failed("Не найдено имя файла"))?,
    );
    for candidate in [
        &path,
        &with_suffix(&path, ".part"),
        &with_suffix(&path, ".part.json"),
    ] {
        file_length(candidate)?;
    }
    Ok(path)
}

fn ensure_directory(path: &Path, create: bool) -> AppResult<()> {
    if create {
        match fs::create_dir(path) {
            Ok(()) => (),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => (),
            Err(error) => return Err(failed(error)),
        }
    }
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() && path.canonicalize().map_err(failed)? == path => Ok(()),
        Err(error) if !create && error.kind() == ErrorKind::NotFound => Ok(()),
        _ => Err(failed(
            "Каталог загрузки пересекает символьную ссылку или не является папкой",
        )),
    }
}

pub(super) fn file_length(path: &Path) -> AppResult<Option<u64>> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Ok(Some(meta.len())),
        Ok(_) => Err(failed(
            "Путь загрузки пересекает ссылку или не является файлом",
        )),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(failed(error)),
    }
}

pub(crate) fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut value = path.as_os_str().to_os_string();
    value.push(suffix);
    value.into()
}

pub(super) fn remove(path: &Path) -> AppResult<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(failed(error)),
    }
}
