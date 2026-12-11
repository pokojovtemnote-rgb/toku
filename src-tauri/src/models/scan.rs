use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::models::{import_paths, LocalModel};

fn collect(root: &Path, depth: usize, output: &mut Vec<PathBuf>) {
    if depth == 0 || output.len() >= 10_000 {
        return;
    }
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            collect(&entry.path(), depth - 1, output);
        } else if kind.is_file() {
            output.push(entry.path());
        }
    }
}

fn ollama(root: &Path, output: &mut Vec<PathBuf>) {
    let mut manifests = Vec::new();
    collect(&root.join("manifests"), 8, &mut manifests);
    for path in manifests {
        if fs::metadata(&path).map_or(true, |metadata| metadata.len() > 1024 * 1024) {
            continue;
        }
        let Ok(bytes) = fs::read(&path) else { continue };
        if bytes.len() > 1024 * 1024 {
            continue;
        }
        let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            continue;
        };
        let Some(layers) = value.get("layers").and_then(|v| v.as_array()) else {
            continue;
        };
        for layer in layers {
            if layer.get("mediaType").and_then(|v| v.as_str())
                != Some("application/vnd.ollama.image.model")
            {
                continue;
            }
            let Some(digest) = layer
                .get("digest")
                .and_then(|v| v.as_str())
                .and_then(|v| v.strip_prefix("sha256:"))
            else {
                continue;
            };
            if digest.len() != 64 || !digest.bytes().all(|c| c.is_ascii_hexdigit()) {
                continue;
            }
            let blob = root.join("blobs").join(format!("sha256-{digest}"));
            if fs::symlink_metadata(&blob).map_or(true, |m| !m.file_type().is_file()) {
                continue;
            }
            let Ok(mut file) = fs::File::open(&blob) else {
                continue;
            };
            let mut magic = [0; 4];
            if file.read_exact(&mut magic).is_ok() && &magic == b"GGUF" {
                output.push(blob);
            }
        }
    }
}

pub fn scan(folder: Option<PathBuf>, registered: Vec<LocalModel>) -> Vec<LocalModel> {
    let mut candidates = Vec::new();
    if let Some(home) = folder
        .is_none()
        .then(|| std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }))
        .flatten()
    {
        let home = PathBuf::from(home);
        let mut files = Vec::new();
        collect(&home.join(".lmstudio").join("models"), 8, &mut files);
        candidates.extend(files.into_iter().map(|p| (p, "external:lmstudio")));
        let mut blobs = Vec::new();
        let root = std::env::var_os("OLLAMA_MODELS")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".ollama").join("models"));
        ollama(&root, &mut blobs);
        #[cfg(target_os = "linux")]
        if std::env::var_os("OLLAMA_MODELS").is_none() {
            ollama(Path::new("/usr/share/ollama/.ollama/models"), &mut blobs);
        }
        candidates.extend(blobs.into_iter().map(|p| (p, "external:ollama")));
    }
    if let Some(folder) = folder {
        let mut files = Vec::new();
        collect(&folder, 8, &mut files);
        candidates.extend(files.into_iter().map(|p| (p, "external:folder")));
    }
    let mut seen: HashSet<PathBuf> = registered
        .iter()
        .flat_map(|m| std::iter::once(&m.path).chain(m.split_paths.iter()))
        .map(|p| p.canonicalize().unwrap_or_else(|_| p.clone()))
        .collect();
    let mut result = Vec::new();
    for (path, source) in candidates {
        let Ok(path) = path.canonicalize() else {
            continue;
        };
        if seen.contains(&path) {
            continue;
        }
        let model = if source == "external:ollama" {
            let Ok(metadata) = crate::gguf::inspect(&path) else {
                continue;
            };
            if metadata.split_count.unwrap_or(1) > 1 {
                continue;
            }
            let Ok(info) = fs::metadata(&path) else {
                continue;
            };
            LocalModel {
                id: uuid::Uuid::new_v4().simple().to_string(),
                name: metadata
                    .name
                    .clone()
                    .unwrap_or_else(|| "Ollama model".into()),
                architecture: metadata.architecture.clone(),
                quantization: metadata.quantization.clone(),
                size_bytes: info.len(),
                path,
                split_paths: Vec::new(),
                mmproj_path: None,
                source: source.into(),
                source_repo: None,
                status: "ready".into(),
                metadata,
                created_at_ms: std::time::UNIX_EPOCH
                    .elapsed()
                    .map_or(0, |t| t.as_millis() as u64),
            }
        } else {
            let Ok(mut models) = import_paths(std::slice::from_ref(&path), None) else {
                continue;
            };
            let Some(mut model) = models.pop() else {
                continue;
            };
            if model
                .split_paths
                .iter()
                .chain(model.mmproj_path.iter())
                .any(|p| p.parent() != path.parent())
            {
                continue;
            }
            model.source = source.into();
            model
        };
        if seen.contains(&model.path) || model.split_paths.iter().any(|p| seen.contains(p)) {
            continue;
        }
        seen.insert(model.path.clone());
        seen.extend(model.split_paths.iter().cloned());
        result.push(model);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn gguf(path: &Path) {
        let mut file = fs::File::create(path).unwrap();
        file.write_all(b"GGUF\x03\0\0\0").unwrap();
        file.write_all(&0u64.to_le_bytes()).unwrap();
        file.write_all(&1u64.to_le_bytes()).unwrap();
        file.write_all(&20u64.to_le_bytes()).unwrap();
        file.write_all(b"general.architecture").unwrap();
        file.write_all(&8u32.to_le_bytes()).unwrap();
        file.write_all(&5u64.to_le_bytes()).unwrap();
        file.write_all(b"llama").unwrap();
    }

    #[test]
    fn folder_scan_inspects_and_deduplicates() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("model.gguf");
        gguf(&path);
        fs::write(dir.path().join("bad.gguf"), b"broken").unwrap();
        let found = scan(Some(dir.path().into()), Vec::new());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].source, "external:folder");
        assert!(scan(Some(dir.path().into()), found).is_empty());
    }

    #[test]
    fn split_model_is_registered_once_and_deduplicated() {
        let dir = tempfile::tempdir().unwrap();
        gguf(&dir.path().join("model-00001-of-00002.gguf"));
        gguf(&dir.path().join("model-00002-of-00002.gguf"));
        let found = scan(Some(dir.path().into()), Vec::new());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].split_paths.len(), 2);
        assert!(scan(Some(dir.path().into()), found).is_empty());
    }
    #[test]
    fn ollama_manifest_only_returns_matching_gguf_blobs() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("manifests")).unwrap();
        fs::create_dir(dir.path().join("blobs")).unwrap();
        let good = "a".repeat(64);
        let bad = "b".repeat(64);
        let layer = |digest: &str| serde_json::json!({"mediaType":"application/vnd.ollama.image.model","digest":format!("sha256:{digest}")});
        fs::write(
            dir.path().join("manifests").join("model"),
            serde_json::to_vec(&serde_json::json!({"layers":[layer(&good),layer(&bad)]})).unwrap(),
        )
        .unwrap();
        gguf(&dir.path().join("blobs").join(format!("sha256-{good}")));
        fs::write(
            dir.path().join("blobs").join(format!("sha256-{bad}")),
            b"bad",
        )
        .unwrap();
        let mut found = Vec::new();
        ollama(dir.path(), &mut found);
        assert_eq!(found.len(), 1);
    }
}
