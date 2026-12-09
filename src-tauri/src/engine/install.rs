use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tokio::sync::Mutex;

use super::{
    engine_error, manifest, now_ms, AssetKind, AssetSpec, EngineInstall, EngineSpec, InstallPhase,
    InstallProgress, Manifest,
};
use crate::error::{AppError, AppResult};

const CHUNK_SIZE: usize = 64 * 1024;
static INSTALL_LOCK: Mutex<()> = Mutex::const_new(());

pub struct EngineStore {
    root: PathBuf,
}

impl EngineStore {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    fn destination(&self, manifest: &Manifest, spec: &EngineSpec) -> AppResult<PathBuf> {
        let engine = spec
            .assets
            .iter()
            .find(|asset| asset.kind == AssetKind::Engine)
            .ok_or_else(|| install_error("Engine asset is missing"))?;
        if engine.sha256.len() != 64
            || !engine
                .sha256
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err(install_error("Invalid engine SHA256 in manifest"));
        }
        Ok(std::env::current_dir()
            .map_err(install_error)?
            .join(&self.root)
            .join("engines")
            .join(&manifest.tag)
            .join(&spec.id)
            .join(&engine.sha256[..8]))
    }

    pub fn installed(
        &self,
        manifest: &Manifest,
        spec: &EngineSpec,
    ) -> AppResult<Option<EngineInstall>> {
        let path = self.destination(manifest, spec)?;
        let data = match fs::read(path.join(".complete")) {
            Ok(data) => data,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(install_error(error)),
        };
        let Ok(marker) = serde_json::from_slice::<Complete>(&data) else {
            return Ok(None);
        };
        if marker.spec_id != spec.id || marker.version != manifest.version {
            return Ok(None);
        }
        Ok(find_executable(&path, &spec.executable)
            .map_err(install_error)?
            .map(|exe| marker.install(spec, &path, &exe)))
    }

    fn activate(
        &self,
        manifest: &Manifest,
        spec: &EngineSpec,
        staging: &Path,
        relative_exe: &Path,
        marker: Complete,
    ) -> AppResult<EngineInstall> {
        let destination = self.destination(manifest, spec)?;
        if let Err(error) = fs::rename(staging, &destination) {
            if let Some(install) = self.installed(manifest, spec)? {
                return Ok(install);
            }
            if !fs::symlink_metadata(&destination).is_ok_and(|metadata| metadata.is_dir()) {
                return Err(install_error(error));
            }
            // Replace only the incomplete directory at this hash. Prior
            // complete builds at other hashes are kept for rollback.
            let parent = destination
                .parent()
                .ok_or_else(|| install_error("Missing engine directory"))?;
            let backup = tempfile::Builder::new()
                .prefix(".incomplete-")
                .tempdir_in(parent)
                .map_err(install_error)?;
            let incomplete = backup.path().join("build");
            fs::rename(&destination, &incomplete).map_err(install_error)?;
            if let Err(error) = fs::rename(staging, &destination) {
                if let Err(restore_error) = fs::rename(&incomplete, &destination) {
                    let path = backup.keep();
                    return Err(install_error(format!(
                        "{error}; could not restore incomplete build from {}: {restore_error}",
                        path.display()
                    )));
                }
                return Err(install_error(error));
            }
        }
        Ok(marker.install(spec, &destination, &destination.join(relative_exe)))
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Complete {
    spec_id: String,
    version: String,
    installed_at_ms: u64,
    size_bytes: u64,
}

impl Complete {
    fn install(self, spec: &EngineSpec, path: &Path, exe: &Path) -> EngineInstall {
        EngineInstall {
            spec_id: self.spec_id,
            backend: spec.backend,
            path: path.display().to_string(),
            executable: exe.display().to_string(),
            version: self.version,
            installed_at_ms: self.installed_at_ms,
            size_bytes: self.size_bytes,
        }
    }
}

pub async fn install_engine(
    spec: &EngineSpec,
    store: &EngineStore,
    on_progress: impl Fn(InstallProgress) + Send + Sync,
) -> AppResult<EngineInstall> {
    let manifest = manifest()?;
    // Installation paths and URLs may only come from the pinned manifest.
    let spec = manifest
        .find(&spec.id)
        .ok_or_else(|| install_error("Unknown engine spec"))?;
    let _guard = INSTALL_LOCK.lock().await;
    let total = spec.assets.iter().map(|asset| asset.size).sum();
    if let Some(install) = store.installed(&manifest, spec)? {
        report(&on_progress, InstallPhase::Done, None, total, total, None);
        return Ok(install);
    }
    report(&on_progress, InstallPhase::Resolve, None, 0, total, None);
    let result = install_new(&manifest, spec, store, total, &on_progress).await;
    match &result {
        Ok(_) => report(&on_progress, InstallPhase::Done, None, total, total, None),
        Err(error) => report(
            &on_progress,
            InstallPhase::Failed,
            None,
            0,
            total,
            Some(error.message.clone()),
        ),
    }
    result
}

async fn install_new(
    manifest: &Manifest,
    spec: &EngineSpec,
    store: &EngineStore,
    total: u64,
    on_progress: &(impl Fn(InstallProgress) + Send + Sync),
) -> AppResult<EngineInstall> {
    let destination = store.destination(manifest, spec)?;
    let parent = destination
        .parent()
        .ok_or_else(|| install_error("Missing engine directory"))?;
    fs::create_dir_all(parent).map_err(install_error)?;
    let staging = tempfile::Builder::new()
        .prefix(&format!(".staging-{}-", std::process::id()))
        .tempdir_in(parent)
        .map_err(install_error)?;
    let downloads = tempfile::Builder::new()
        .prefix(".downloads-")
        .tempdir_in(parent)
        .map_err(install_error)?;
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(60))
        .build()
        .map_err(download_error)?;

    let mut received = 0;
    for (index, asset) in spec.assets.iter().enumerate() {
        let path = downloads.path().join(index.to_string());
        received += download(&client, &manifest.tag, asset, &path, |bytes| {
            report(
                on_progress,
                InstallPhase::Download,
                Some(asset),
                received + bytes,
                total,
                None,
            );
        })
        .await?;
    }

    let (staging, downloads) = run_archive_phase(
        staging,
        downloads,
        spec,
        total,
        on_progress,
        InstallPhase::Verify,
    )
    .await?;
    let (staging, _downloads) = run_archive_phase(
        staging,
        downloads,
        spec,
        total,
        on_progress,
        InstallPhase::Extract,
    )
    .await?;
    let exe = find_executable(staging.path(), &spec.executable)
        .map_err(install_error)?
        .ok_or_else(|| {
            install_error(format!(
                "Executable {} is missing from archives",
                spec.executable
            ))
        })?;
    let relative_exe = exe.strip_prefix(staging.path()).map_err(install_error)?;
    let marker = Complete {
        spec_id: spec.id.clone(),
        version: manifest.version.clone(),
        installed_at_ms: now_ms(),
        size_bytes: total,
    };
    let file = File::create(staging.path().join(".complete")).map_err(install_error)?;
    serde_json::to_writer(&file, &marker).map_err(install_error)?;
    file.sync_all().map_err(install_error)?;
    drop(file);
    report(
        on_progress,
        InstallPhase::Activate,
        None,
        total,
        total,
        None,
    );
    store.activate(manifest, spec, staging.path(), relative_exe, marker)
}

async fn run_archive_phase(
    staging: tempfile::TempDir,
    downloads: tempfile::TempDir,
    spec: &EngineSpec,
    total: u64,
    on_progress: &(impl Fn(InstallProgress) + Send + Sync),
    phase: InstallPhase,
) -> AppResult<(tempfile::TempDir, tempfile::TempDir)> {
    // Move directory guards into the blocking task so cancellation cannot remove
    // the directories while a worker is still opening or writing files.
    report(on_progress, phase, None, total, total, None);
    let assets = spec.assets.clone();
    let executable = spec.executable.clone();
    tokio::task::spawn_blocking(move || {
        if phase == InstallPhase::Verify {
            for (index, asset) in assets.iter().enumerate() {
                verify_sha256(&downloads.path().join(index.to_string()), &asset.sha256)?;
            }
        } else {
            for (index, asset) in assets
                .iter()
                .enumerate()
                .filter(|(_, asset)| asset.kind == AssetKind::Engine)
            {
                extract(
                    &downloads.path().join(index.to_string()),
                    &asset.name,
                    staging.path(),
                )?;
            }
            let exe = find_executable(staging.path(), &executable)
                .map_err(install_error)?
                .ok_or_else(|| {
                    install_error(format!(
                        "Executable {executable} is missing from engine archive"
                    ))
                })?;
            let engine_dir = exe
                .parent()
                .ok_or_else(|| install_error("Missing executable directory"))?;
            for (index, asset) in assets
                .iter()
                .enumerate()
                .filter(|(_, asset)| asset.kind == AssetKind::Runtime)
            {
                extract_runtime(
                    &downloads.path().join(index.to_string()),
                    &asset.name,
                    engine_dir,
                )?;
            }
        }
        Ok((staging, downloads))
    })
    .await
    .map_err(install_error)?
}

async fn download(
    client: &reqwest::Client,
    tag: &str,
    asset: &AssetSpec,
    path: &Path,
    progress: impl Fn(u64),
) -> AppResult<u64> {
    let url = format!(
        "https://github.com/ggml-org/llama.cpp/releases/download/{tag}/{}",
        asset.name
    );
    let mut response = client
        .get(url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(download_error)?;
    let mut file = tokio::fs::File::create(path).await.map_err(install_error)?;
    let mut received = 0;
    progress(received);
    let result: AppResult<()> = async {
        while let Some(bytes) = response.chunk().await.map_err(download_error)? {
            for chunk in bytes.chunks(CHUNK_SIZE) {
                received += chunk.len() as u64;
                if received > asset.size {
                    return Err(download_error(format!(
                        "Unexpected size for {}",
                        asset.name
                    )));
                }
                file.write_all(chunk).await.map_err(install_error)?;
                progress(received);
            }
        }
        Ok(())
    }
    .await;
    // Finish pending filesystem I/O before the temp directory is removed,
    // including after an HTTP read failure.
    let flushed = file.flush().await;
    result?;
    flushed.map_err(install_error)?;
    if received != asset.size {
        return Err(download_error(format!(
            "Incomplete download for {}",
            asset.name
        )));
    }
    Ok(received)
}

fn verify_sha256(path: &Path, expected: &str) -> AppResult<()> {
    let mut file = File::open(path).map_err(install_error)?;
    let mut buffer = [0; CHUNK_SIZE];
    let mut hash = Sha256::new();
    loop {
        let count = file.read(&mut buffer).map_err(install_error)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    let actual = format!("{:x}", hash.finalize());
    if actual != expected {
        return Err(engine_error(
            "engine_hash_mismatch",
            format!("Expected SHA256 {expected}, got {actual}"),
            true,
        ));
    }
    Ok(())
}

fn safe_archive_path(name: &str) -> AppResult<PathBuf> {
    let mut path = PathBuf::new();
    if name.starts_with(['/', '\\']) {
        return Err(unsafe_archive(name));
    }
    for part in name
        .split(['/', '\\'])
        .filter(|part| !matches!(*part, "" | "."))
    {
        let stem = part
            .split('.')
            .next()
            .unwrap_or("")
            .trim_end()
            .to_ascii_uppercase();
        let reserved = matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) || stem
            .strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT"))
            .is_some_and(|number| {
                matches!(
                    number,
                    "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            });
        if part.ends_with(['.', ' '])
            || part.contains([':', '<', '>', '"', '|', '?', '*'])
            || part.chars().any(|ch| ch.is_control())
            || reserved
            || matches!(
                part.to_ascii_lowercase().as_str(),
                ".complete" | ".capabilities.json"
            )
        {
            return Err(unsafe_archive(name));
        }
        path.push(part);
    }
    Ok(path)
}

fn extract(path: &Path, asset: &str, staging: &Path) -> AppResult<()> {
    let file = File::open(path).map_err(install_error)?;
    if asset.ends_with(".zip") {
        let mut zip = zip::ZipArchive::new(file).map_err(install_error)?;
        for index in 0..zip.len() {
            let mut entry = zip.by_index(index).map_err(install_error)?;
            let relative = safe_archive_path(entry.name())?;
            let mode = entry.unix_mode().unwrap_or(0);
            if !matches!(mode & 0o170000, 0 | 0o100000 | 0o040000) {
                return Err(unsafe_archive(entry.name()));
            }
            if entry.is_dir() {
                fs::create_dir_all(staging.join(relative)).map_err(install_error)?;
            } else {
                extract_file(staging, &relative, &mut entry, mode)?;
            }
        }
    } else if asset.ends_with(".tar.gz") {
        let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(file));
        let mut aliases = Vec::new();
        for entry in tar.entries().map_err(install_error)? {
            let mut entry = entry.map_err(install_error)?;
            let name = entry.path().map_err(install_error)?;
            let name = name
                .to_str()
                .ok_or_else(|| unsafe_archive("Invalid archive path encoding"))?;
            let relative = safe_archive_path(name)?;
            let kind = entry.header().entry_type();
            if kind.is_dir() {
                fs::create_dir_all(staging.join(relative)).map_err(install_error)?;
            } else if kind.is_file() {
                let mode = entry.header().mode().map_err(install_error)?;
                extract_file(staging, &relative, &mut entry, mode)?;
            } else if kind.is_symlink() || kind.is_hard_link() {
                let target = entry
                    .link_name()
                    .map_err(install_error)?
                    .ok_or_else(|| unsafe_archive(name))?;
                let target =
                    safe_archive_path(target.to_str().ok_or_else(|| unsafe_archive(name))?)?;
                if relative.as_os_str().is_empty() || target.as_os_str().is_empty() {
                    return Err(unsafe_archive(name));
                }
                let base = if kind.is_symlink() {
                    relative.parent().ok_or_else(|| unsafe_archive(name))?
                } else {
                    Path::new("")
                };
                aliases.push((staging.join(base).join(target), staging.join(relative)));
            } else {
                return Err(unsafe_archive(name));
            }
        }
        materialize_tar_aliases(aliases)?;
    } else {
        return Err(install_error(format!("Unsupported archive: {asset}")));
    }
    Ok(())
}

fn materialize_tar_aliases(mut aliases: Vec<(PathBuf, PathBuf)>) -> AppResult<()> {
    // Resolve links only after file extraction. Materializing regular files
    // prevents an archive link from redirecting any subsequent filesystem write.
    while !aliases.is_empty() {
        let count = aliases.len();
        let mut unresolved = Vec::new();
        for (target, alias) in aliases {
            if !target.is_file() {
                unresolved.push((target, alias));
                continue;
            }
            let parent = alias
                .parent()
                .ok_or_else(|| unsafe_archive(alias.display()))?;
            fs::create_dir_all(parent).map_err(install_error)?;
            let mut file = File::options()
                .write(true)
                .create_new(true)
                .open(alias)
                .map_err(install_error)?;
            let mut target = File::open(target).map_err(install_error)?;
            io::copy(&mut target, &mut file).map_err(install_error)?;
            file.set_permissions(target.metadata().map_err(install_error)?.permissions())
                .map_err(install_error)?;
        }
        if unresolved.len() == count {
            return Err(unsafe_archive("Missing or circular tar link target"));
        }
        aliases = unresolved;
    }
    Ok(())
}

fn extract_runtime(archive: &Path, name: &str, engine_dir: &Path) -> AppResult<()> {
    let staging = tempfile::tempdir_in(engine_dir).map_err(install_error)?;
    extract(archive, name, staging.path())?;
    let mut entries = fs::read_dir(staging.path()).map_err(install_error)?;
    let first = entries.next().transpose().map_err(install_error)?;
    let source = match first {
        Some(entry)
            if entry.file_type().map_err(install_error)?.is_dir() && entries.next().is_none() =>
        {
            entry.path()
        }
        _ => staging.path().to_path_buf(),
    };
    drop(entries);
    merge_runtime(&source, engine_dir)
}

fn merge_runtime(source: &Path, destination: &Path) -> AppResult<()> {
    for entry in fs::read_dir(source).map_err(install_error)? {
        let entry = entry.map_err(install_error)?;
        let target = destination.join(entry.file_name());
        if entry.file_type().map_err(install_error)?.is_dir() {
            fs::create_dir_all(&target).map_err(install_error)?;
            merge_runtime(&entry.path(), &target)?;
        } else if target.exists() {
            return Err(install_error(format!(
                "Runtime archive also contains {}",
                target.display()
            )));
        } else {
            fs::rename(entry.path(), target).map_err(install_error)?;
        }
    }
    Ok(())
}

fn extract_file(
    staging: &Path,
    relative: &Path,
    reader: &mut impl Read,
    mode: u32,
) -> AppResult<()> {
    if relative.as_os_str().is_empty() {
        return Err(unsafe_archive("Empty file path"));
    }
    let path = staging.join(relative);
    let parent = path
        .parent()
        .ok_or_else(|| unsafe_archive(path.display()))?;
    fs::create_dir_all(parent).map_err(install_error)?;
    let mut file = File::create(path).map_err(install_error)?;
    io::copy(reader, &mut file).map_err(install_error)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(mode & 0o777))
            .map_err(install_error)?;
    }
    #[cfg(not(unix))]
    let _ = mode;
    Ok(())
}

fn find_executable(directory: &Path, executable: &str) -> io::Result<Option<PathBuf>> {
    let mut pending = vec![directory.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_file() && entry.file_name() == executable {
                return Ok(Some(entry.path()));
            }
            if kind.is_dir() {
                pending.push(entry.path());
            }
        }
    }
    Ok(None)
}

fn report(
    on_progress: &impl Fn(InstallProgress),
    phase: InstallPhase,
    asset: Option<&AssetSpec>,
    received: u64,
    total: u64,
    message: Option<String>,
) {
    on_progress(InstallProgress {
        phase,
        asset: asset.map(|asset| asset.name.clone()),
        received,
        total,
        percent: if total == 0 {
            0.0
        } else {
            (received as f64 * 100.0 / total as f64) as f32
        },
        message,
    });
}

fn install_error(error: impl ToString) -> AppError {
    engine_error("engine_install", error, true)
}

fn download_error(error: impl ToString) -> AppError {
    engine_error("engine_download", error, true)
}

fn unsafe_archive(path: impl ToString) -> AppError {
    engine_error(
        "engine_archive_unsafe",
        format!("Unsafe archive entry: {}", path.to_string()),
        false,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn activation_recovers_an_incomplete_destination() {
        let dir = tempfile::tempdir().unwrap();
        let store = EngineStore::new(dir.path().to_path_buf());
        let manifest = super::super::manifest().unwrap();
        let spec = &manifest.engines[0];
        let destination = store.destination(&manifest, spec).unwrap();
        fs::create_dir_all(&destination).unwrap();
        fs::write(destination.join("partial"), "").unwrap();
        let previous = destination.with_file_name("previous");
        fs::create_dir(&previous).unwrap();
        let staging = tempfile::tempdir_in(destination.parent().unwrap()).unwrap();
        let exe = Path::new(&spec.executable);
        fs::write(staging.path().join(exe), "").unwrap();
        let marker = Complete {
            spec_id: spec.id.clone(),
            version: manifest.version.clone(),
            installed_at_ms: 42,
            size_bytes: 0,
        };
        fs::write(
            staging.path().join(".complete"),
            serde_json::to_vec(&marker).unwrap(),
        )
        .unwrap();
        store
            .activate(&manifest, spec, staging.path(), exe, marker)
            .unwrap();
        assert!(store.installed(&manifest, spec).unwrap().is_some());
        assert!(!destination.join("partial").exists());
        assert!(previous.is_dir());
    }

    #[test]
    fn wrapped_runtime_is_placed_beside_executable() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("runtime.zip");
        let engine_dir = dir.path().join("engine").join("bin");
        fs::create_dir_all(&engine_dir).unwrap();
        let mut zip = zip::ZipWriter::new(File::create(&archive).unwrap());
        zip.start_file(
            "cudart/libcudart.dll",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zip.write_all(b"runtime").unwrap();
        zip.finish().unwrap();
        extract_runtime(&archive, "runtime.zip", &engine_dir).unwrap();
        assert_eq!(
            fs::read(engine_dir.join("libcudart.dll")).unwrap(),
            b"runtime"
        );
    }

    #[test]
    fn tar_shared_library_aliases_are_materialized_as_regular_files() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("engine.tar.gz");
        let file = File::create(&archive).unwrap();
        let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(
            file,
            flate2::Compression::fast(),
        ));
        for (name, target) in [
            ("bin/libexample.so", "libexample.so.1"),
            ("bin/libexample.so.1", "libexample.so.1.0"),
        ] {
            let mut link = tar::Header::new_gnu();
            link.set_entry_type(tar::EntryType::Symlink);
            link.set_size(0);
            tar.append_link(&mut link, name, target).unwrap();
        }
        let mut file = tar::Header::new_gnu();
        file.set_mode(0o644);
        file.set_size(3);
        tar.append_data(&mut file, "bin/libexample.so.1.0", &b"lib"[..])
            .unwrap();
        tar.into_inner().unwrap().finish().unwrap();
        let output = dir.path().join("extracted");
        extract(&archive, "engine.tar.gz", &output).unwrap();
        let alias = output.join("bin/libexample.so");
        assert_eq!(fs::read(&alias).unwrap(), b"lib");
        assert!(fs::symlink_metadata(alias).unwrap().is_file());
    }

    #[test]
    fn archive_paths_reject_escapes() {
        for path in [
            "../x",
            "/abs",
            r"C:\x",
            r"folder\..\x",
            "nested/x.dll:stream",
        ] {
            assert_eq!(
                safe_archive_path(path).unwrap_err().code,
                "engine_archive_unsafe"
            );
        }
        assert_eq!(
            safe_archive_path("nested/x.dll").unwrap(),
            Path::new("nested/x.dll")
        );
    }

    #[test]
    fn wrong_hash_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("download");
        fs::write(&path, "abc").unwrap();
        assert_eq!(
            verify_sha256(&path, &"0".repeat(64)).unwrap_err().code,
            "engine_hash_mismatch"
        );
    }

    #[test]
    fn finds_nested_executable() {
        let dir = tempfile::tempdir().unwrap();
        let nested = dir.path().join("bin");
        fs::create_dir(&nested).unwrap();
        let exe = nested.join("llama-server.exe");
        fs::write(&exe, "").unwrap();
        assert_eq!(
            find_executable(dir.path(), "llama-server.exe").unwrap(),
            Some(exe)
        );
    }

    #[tokio::test]
    async fn repeated_install_skips_download() {
        let dir = tempfile::tempdir().unwrap();
        let store = EngineStore::new(dir.path().to_path_buf());
        let manifest = super::super::manifest().unwrap();
        let spec = &manifest.engines[0];
        let destination = store.destination(&manifest, spec).unwrap();
        fs::create_dir_all(&destination).unwrap();
        fs::write(destination.join(&spec.executable), "").unwrap();
        fs::write(
            destination.join(".complete"),
            serde_json::json!({
                "specId": spec.id,
                "version": manifest.version,
                "installedAtMs": 42,
                "sizeBytes": 12,
            })
            .to_string(),
        )
        .unwrap();
        for _ in 0..2 {
            let result = install_engine(spec, &store, |event| {
                assert_eq!(event.phase, InstallPhase::Done)
            })
            .await
            .unwrap();
            assert_eq!(result.installed_at_ms, 42);
        }
    }
}
