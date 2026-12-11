use std::collections::BTreeSet;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{de::DeserializeOwned, Serialize};

use super::Db;
use crate::download::paths::with_suffix;
use crate::error::{AppError, AppResult};
use crate::gguf::quantization_for_path;
use crate::models::{DeleteReport, LocalModel};

const COLUMNS: &str = "id, name, architecture, quantization, size_bytes, path, split_paths, \
    mmproj_path, source, source_repo, status, metadata, created_at";

impl Db {
    pub fn save_models(&self, models: Vec<LocalModel>) -> AppResult<Vec<LocalModel>> {
        let mut connection = self.lock()?;
        let tx = connection.transaction()?;
        let mut saved = Vec::with_capacity(models.len());
        for model in models {
            let path = path_text(&model.path)?;
            let projector = model.mmproj_path.as_deref().map(path_text).transpose()?;
            let size =
                i64::try_from(model.size_bytes).map_err(|error| AppError::db(error.to_string()))?;
            let created = i64::try_from(model.created_at_ms)
                .map_err(|error| AppError::db(error.to_string()))?;
            tx.execute(
                "INSERT INTO models (id, name, architecture, quantization, size_bytes, path,
                    split_paths, mmproj_path, source, source_repo, status, metadata, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
                 ON CONFLICT(path) DO UPDATE SET
                    name = excluded.name, architecture = excluded.architecture,
                    quantization = excluded.quantization, size_bytes = excluded.size_bytes,
                    split_paths = excluded.split_paths, mmproj_path = excluded.mmproj_path,
                    source = excluded.source, source_repo = excluded.source_repo,
                    status = excluded.status, metadata = excluded.metadata
                 WHERE models.source = 'local' OR excluded.source = 'huggingface'",
                params![
                    model.id,
                    model.name,
                    model.architecture,
                    model.quantization,
                    size,
                    path,
                    encode(&model.split_paths)?,
                    projector,
                    model.source,
                    model.source_repo,
                    model.status,
                    encode(&model.metadata)?,
                    created
                ],
            )?;
            saved.push(tx.query_row(
                &format!("SELECT {COLUMNS} FROM models WHERE path = ?1"),
                [path],
                decode_model,
            )?);
        }
        tx.commit()?;
        Ok(saved)
    }

    pub fn model(&self, id: &str) -> AppResult<LocalModel> {
        let connection = self.lock()?;
        load_model(&connection, id)
    }

    pub fn models(&self) -> AppResult<Vec<LocalModel>> {
        let connection = self.lock()?;
        list_models(&connection)
    }

    pub fn delete_model(&self, id: &str, delete_files: bool) -> AppResult<DeleteReport> {
        let mut connection = self.lock()?;
        let tx = connection.transaction()?;
        let model = load_model(&tx, id)?;
        let mut report = DeleteReport::default();
        if delete_files && !model.source.starts_with("external:") {
            let mut pending = model_paths(&model)
                .flat_map(|path| {
                    [
                        path.to_path_buf(),
                        with_suffix(path, ".part"),
                        with_suffix(path, ".part.json"),
                    ]
                })
                .collect();
            report.freed_bytes = delete_files_with_retry(&mut pending);
            report.remaining_paths = pending
                .into_iter()
                .map(|path| path.to_string_lossy().into_owned())
                .collect();
            if !report.remaining_paths.is_empty() {
                return Ok(report);
            }
        }
        tx.execute("DELETE FROM models WHERE id = ?1", [id])?;
        tx.commit()?;
        report.verified_deleted = true;
        Ok(report)
    }
}

fn model_paths(model: &LocalModel) -> impl Iterator<Item = &Path> {
    std::iter::once(model.path.as_path())
        .chain(model.split_paths.iter().map(PathBuf::as_path))
        .chain(model.mmproj_path.as_deref())
}

fn list_models(connection: &Connection) -> AppResult<Vec<LocalModel>> {
    let mut statement = connection.prepare(&format!(
        "SELECT {COLUMNS} FROM models ORDER BY created_at DESC, id"
    ))?;
    let models = statement
        .query_map([], decode_model)?
        .collect::<Result<_, _>>()?;
    Ok(models)
}

pub(super) fn repair_quantization(tx: &rusqlite::Transaction<'_>) -> AppResult<()> {
    for mut model in list_models(tx)? {
        let quantization = quantization_for_path(&model.path, model.metadata.file_type);
        if model.quantization != quantization || model.metadata.quantization != quantization {
            model.metadata.quantization = quantization.clone();
            tx.execute(
                "UPDATE models SET quantization = ?1, metadata = ?2 WHERE id = ?3",
                params![quantization, encode(&model.metadata)?, model.id],
            )?;
        }
    }
    Ok(())
}

fn load_model(connection: &Connection, id: &str) -> AppResult<LocalModel> {
    connection
        .query_row(
            &format!("SELECT {COLUMNS} FROM models WHERE id = ?1"),
            [id],
            decode_model,
        )
        .optional()?
        .ok_or_else(|| not_found(format!("Модель {id} не найдена")))
}

pub(crate) fn not_found(message: String) -> AppError {
    AppError {
        code: "model_not_found",
        message,
        retryable: false,
    }
}

fn delete_files_with_retry(paths: &mut BTreeSet<PathBuf>) -> u64 {
    let mut freed = 0u64;
    for attempt in 0..5 {
        if attempt != 0 {
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        paths.retain(|path| {
            if let Ok(metadata) = path.symlink_metadata() {
                if path.ancestors().skip(1).all(|parent| {
                    parent.as_os_str().is_empty()
                        || parent
                            .symlink_metadata()
                            .is_ok_and(|parent| parent.is_dir() && !parent.file_type().is_symlink())
                }) && remove_file_entry(path, &metadata).is_ok()
                    && metadata.is_file()
                {
                    freed = freed.saturating_add(metadata.len());
                }
            }
            // Unlike exists(), check the entry itself, including dangling links,
            // and keep paths whose absence cannot be verified.
            !matches!(path.symlink_metadata(), Err(error) if error.kind() == ErrorKind::NotFound)
        });
        if paths.is_empty() {
            break;
        }
    }
    freed
}

fn remove_file_entry(
    path: &Path,
    #[cfg_attr(not(windows), allow(unused_variables))] metadata: &fs::Metadata,
) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileTypeExt;
        if metadata.file_type().is_symlink_dir() {
            return fs::remove_dir(path);
        }
    }
    fs::remove_file(path)
}

fn decode_model(row: &Row<'_>) -> rusqlite::Result<LocalModel> {
    let mut model = LocalModel {
        id: row.get(0)?,
        name: row.get(1)?,
        architecture: row.get(2)?,
        quantization: row.get(3)?,
        size_bytes: decode_unsigned(row, 4)?,
        path: PathBuf::from(row.get::<_, String>(5)?),
        split_paths: decode(row, 6)?,
        mmproj_path: row.get::<_, Option<String>>(7)?.map(PathBuf::from),
        source: row.get(8)?,
        source_repo: row.get(9)?,
        status: row.get(10)?,
        metadata: decode(row, 11)?,
        created_at_ms: decode_unsigned(row, 12)?,
    };
    if model.source.starts_with("external:")
        && (!model.path.is_file() || model.split_paths.iter().any(|path| !path.is_file()))
    {
        model.status = "unavailable".into();
    }
    Ok(model)
}

fn decode_unsigned(row: &Row<'_>, index: usize) -> rusqlite::Result<u64> {
    let number: i64 = row.get(index)?;
    u64::try_from(number).map_err(|_| rusqlite::Error::IntegralValueOutOfRange(index, number))
}

fn decode<T: DeserializeOwned>(row: &Row<'_>, index: usize) -> rusqlite::Result<T> {
    let text: String = row.get(index)?;
    serde_json::from_str(&text).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            index,
            rusqlite::types::Type::Text,
            Box::new(error),
        )
    })
}

fn encode(value: &impl Serialize) -> AppResult<String> {
    serde_json::to_string(value).map_err(|error| AppError::internal(error.to_string()))
}

fn path_text(path: &Path) -> AppResult<&str> {
    path.to_str()
        .ok_or_else(|| AppError::internal("Путь к модели не в Unicode"))
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;
    use crate::models::import_paths;

    /// Resolve the temp root first: on macOS `/var` is a symlink and the
    /// deleter intentionally refuses symlinked parents, so a raw tempdir
    /// path would never be deletable.
    fn tempdir() -> tempfile::TempDir {
        let base =
            std::fs::canonicalize(std::env::temp_dir()).unwrap_or_else(|_| std::env::temp_dir());
        tempfile::Builder::new()
            .prefix("toku-test-")
            .tempdir_in(base)
            .unwrap()
    }

    fn model_at(path: &Path) -> LocalModel {
        let mut file = fs::File::create(path).unwrap();
        file.write_all(b"GGUF\x03\0\0\0").unwrap();
        file.write_all(&0u64.to_le_bytes()).unwrap();
        file.write_all(&1u64.to_le_bytes()).unwrap();
        file.write_all(&20u64.to_le_bytes()).unwrap();
        file.write_all(b"general.architecture").unwrap();
        file.write_all(&8u32.to_le_bytes()).unwrap();
        file.write_all(&5u64.to_le_bytes()).unwrap();
        file.write_all(b"llama").unwrap();
        drop(file);
        import_paths(&[path.into()], None).unwrap().remove(0)
    }

    #[test]
    fn upgrading_v1_preserves_settings_and_deduplicates_saved_models() {
        let dir = tempdir();
        let path = dir.path().join("old.db");
        let connection = Connection::open(&path).unwrap();
        connection
            .execute_batch(include_str!("../../migrations/0001_settings.sql"))
            .unwrap();
        connection.pragma_update(None, "user_version", 1).unwrap();
        connection
            .execute(
                "INSERT INTO settings (key, value, updated_at) VALUES ('app', ?1, 0)",
                [r#"{"revision":7,"preferredCtx":2048}"#],
            )
            .unwrap();
        drop(connection);
        let db = Db::open(&path).unwrap();
        let settings = db.load_settings().unwrap();
        assert_eq!(settings.revision, 7);
        assert_eq!(settings.ctx_limit, Some(2048));
        assert!(settings.hf_token.is_empty());

        let path = dir.path().join("model.gguf");
        let first = db.save_models(vec![model_at(&path)]).unwrap().remove(0);
        let second = db.save_models(vec![model_at(&path)]).unwrap().remove(0);
        assert_eq!(first.id, second.id);
        assert_eq!(first.created_at_ms, second.created_at_ms);
        assert_eq!(db.models().unwrap().len(), 1);
        assert_eq!(db.model(&first.id).unwrap().architecture, "llama");
    }

    #[test]
    fn opening_db_repairs_previously_saved_quantization() {
        let dir = tempdir();
        let db_path = dir.path().join("app.db");
        let db = Db::open(&db_path).unwrap();
        let mut model = model_at(&dir.path().join("Qwen3-VL-4B-Instruct-UD-IQ1_S.gguf"));
        model.source = "huggingface".into();
        model.metadata.file_type = Some(24);
        model.metadata.quantization = Some("IQ3_S".into());
        model.quantization = model.metadata.quantization.clone();
        db.save_models(vec![model.clone()]).unwrap();
        db.lock()
            .unwrap()
            .pragma_update(None, "user_version", 3)
            .unwrap();
        drop(db);

        let upgraded = Db::open(&db_path).unwrap().model(&model.id).unwrap();
        assert_eq!(upgraded.quantization.as_deref(), Some("UD-IQ1_S"));
        assert_eq!(upgraded.metadata.quantization, upgraded.quantization);
        assert_eq!(upgraded.source, "huggingface");
    }

    #[test]
    fn external_models_cannot_delete_files() {
        let dir = tempdir();
        let db = Db::open(&dir.path().join("app.db")).unwrap();
        let mut model = model_at(&dir.path().join("model.gguf"));
        model.source = "external:folder".into();
        let path = model.path.clone();
        let contents = fs::read(&path).unwrap();
        db.save_models(vec![model.clone()]).unwrap();
        let report = db.delete_model(&model.id, true).unwrap();
        assert!(report.verified_deleted);
        assert_eq!(report.freed_bytes, 0);
        assert_eq!(fs::read(path).unwrap(), contents);
        assert!(db.models().unwrap().is_empty());
    }
    #[test]
    fn deletion_without_files_preserves_disk() {
        let dir = tempdir();
        let db = Db::open(&dir.path().join("app.db")).unwrap();
        let mut model = model_at(&dir.path().join("model.gguf"));
        model.source = "huggingface".into();
        let partial = with_suffix(&model.path, ".part");
        fs::write(&partial, b"partial").unwrap();
        db.save_models(vec![model.clone()]).unwrap();
        let report = db.delete_model(&model.id, false).unwrap();
        assert!(report.verified_deleted);
        assert_eq!(report.freed_bytes, 0);
        assert!(report.remaining_paths.is_empty());
        assert!(model.path.is_file());
        assert!(partial.is_file());
        assert!(db.models().unwrap().is_empty());
    }

    #[test]
    fn deletion_removes_shards_projector_and_sidecars() {
        let dir = tempdir();
        let db = Db::open(&dir.path().join("app.db")).unwrap();
        let mut model = model_at(&dir.path().join("model.gguf"));
        let shard = dir.path().join("shard.gguf");
        let projector = dir.path().join("mmproj.gguf");
        model.split_paths = vec![model.path.clone(), shard.clone()];
        model.mmproj_path = Some(projector.clone());
        let mut files = vec![model.path.clone(), shard, projector];
        for path in files.clone() {
            if path != model.path {
                fs::write(&path, b"weights").unwrap();
            }
            for suffix in [".part", ".part.json"] {
                let sidecar = with_suffix(&path, suffix);
                fs::write(&sidecar, b"incomplete").unwrap();
                files.push(sidecar);
            }
        }
        let unrelated = dir.path().join("unrelated.gguf");
        fs::write(&unrelated, b"keep").unwrap();
        let bytes: u64 = files
            .iter()
            .map(|path| fs::metadata(path).unwrap().len())
            .sum();
        db.save_models(vec![model.clone()]).unwrap();
        let report = db.delete_model(&model.id, true).unwrap();
        assert!(report.verified_deleted);
        assert_eq!(report.freed_bytes, bytes);
        assert!(report.remaining_paths.is_empty());
        assert!(files.iter().all(|path| !path.exists()));
        assert!(unrelated.is_file());
        assert!(db.models().unwrap().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn deletion_removes_leaf_links_but_does_not_follow_parent_links() {
        let dir = tempdir();
        let db = Db::open(&dir.path().join("app.db")).unwrap();
        let mut model = model_at(&dir.path().join("model.gguf"));
        let target = dir.path().join("target");
        fs::create_dir(&target).unwrap();
        let projector = target.join("projector.gguf");
        fs::write(&projector, b"preserve").unwrap();
        fs::remove_file(&model.path).unwrap();
        std::os::unix::fs::symlink(&projector, &model.path).unwrap();
        let alias = dir.path().join("alias");
        std::os::unix::fs::symlink(&target, &alias).unwrap();
        model.mmproj_path = Some(alias.join("projector.gguf"));
        db.save_models(vec![model.clone()]).unwrap();
        let report = db.delete_model(&model.id, true).unwrap();
        assert!(!report.verified_deleted);
        assert_eq!(report.freed_bytes, 0);
        assert_eq!(
            report.remaining_paths,
            [model.mmproj_path.unwrap().to_str().unwrap()]
        );
        assert!(!model.path.is_symlink());
        assert!(projector.is_file());
    }

    #[cfg(windows)]
    #[test]
    fn deletion_keeps_database_row_when_a_file_is_locked() {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = tempdir();
        let db = Db::open(&dir.path().join("app.db")).unwrap();
        let model = model_at(&dir.path().join("model.gguf"));
        fs::write(with_suffix(&model.path, ".part"), b"keep going").unwrap();
        db.save_models(vec![model.clone()]).unwrap();
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&model.path)
            .unwrap();
        let report = db.delete_model(&model.id, true).unwrap();
        assert!(!report.verified_deleted);
        assert_eq!(report.freed_bytes, 10);
        assert_eq!(report.remaining_paths, [model.path.to_str().unwrap()]);
        assert_eq!(db.model(&model.id).unwrap().id, model.id);
        drop(lock);
        assert!(db.delete_model(&model.id, true).unwrap().verified_deleted);
    }
}
