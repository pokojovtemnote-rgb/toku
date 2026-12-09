use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use toku_lib::{gguf::inspect, models::import_paths};

fn string(bytes: &mut Vec<u8>, value: &str) {
    bytes.extend((value.len() as u64).to_le_bytes());
    bytes.extend(value.as_bytes());
}

fn header(tensors: u64, pairs: u64) -> Vec<u8> {
    let mut bytes = b"GGUF".to_vec();
    bytes.extend(3u32.to_le_bytes());
    bytes.extend(tensors.to_le_bytes());
    bytes.extend(pairs.to_le_bytes());
    bytes
}

fn number(bytes: &mut Vec<u8>, key: &str, value: u32) {
    string(bytes, key);
    bytes.extend(4u32.to_le_bytes());
    bytes.extend(value.to_le_bytes());
}

fn dense(extra: u64) -> Vec<u8> {
    let mut bytes = header(0, 4 + extra);
    string(&mut bytes, "general.architecture");
    bytes.extend(8u32.to_le_bytes());
    string(&mut bytes, "llama");
    number(&mut bytes, "llama.block_count", 32);
    number(&mut bytes, "llama.attention.head_count", 32);
    number(&mut bytes, "llama.embedding_length", 4096);
    bytes
}

fn write(path: &Path, bytes: Vec<u8>) -> &Path {
    fs::write(path, bytes).unwrap();
    path
}

#[test]
fn dense_metadata_defaults_and_quantization_from_name() {
    let dir = tempfile::tempdir().unwrap();
    let result = inspect(write(&dir.path().join("model-UD-Q4_K_M.gguf"), dense(0))).unwrap();
    assert_eq!(result.kind, "dense");
    assert_eq!(result.architecture, "llama");
    assert_eq!(result.block_count, 32);
    assert_eq!(result.head_count_kv, 32);
    assert_eq!(result.head_dim, Some(128));
    assert_eq!(result.quantization.as_deref(), Some("UD-Q4_K_M"));
}

#[test]
fn filename_quantization_takes_precedence_over_file_type() {
    let dir = tempfile::tempdir().unwrap();
    let mut bytes = dense(1);
    number(&mut bytes, "general.file_type", 24);
    for (name, expected) in [
        ("Qwen3-VL-4B-Instruct-UD-IQ1_S.gguf", "UD-IQ1_S"),
        (
            "Qwen3-VL-4B-Instruct-UD-IQ1_S_XL-00001-of-00002.gguf",
            "UD-IQ1_S_XL",
        ),
        ("model.gguf", "IQ1_S"),
    ] {
        let result = inspect(write(&dir.path().join(name), bytes.clone())).unwrap();
        assert_eq!(result.file_type, Some(24));
        assert_eq!(result.quantization.as_deref(), Some(expected), "{name}");
    }
}

#[test]
fn moe_reads_explicit_metadata_and_split_fields() {
    let dir = tempfile::tempdir().unwrap();
    let mut bytes = dense(6);
    number(&mut bytes, "llama.expert_count", 8);
    number(&mut bytes, "llama.expert_used_count", 2);
    number(&mut bytes, "llama.attention.head_count_kv", 8);
    number(&mut bytes, "general.file_type", 32);
    number(&mut bytes, "split.count", 2);
    number(&mut bytes, "split.no", 1);
    let result = inspect(write(&dir.path().join("model.gguf"), bytes)).unwrap();
    assert_eq!(result.kind, "moe");
    assert_eq!(result.expert_count, 8);
    assert_eq!(result.expert_used_count, 2);
    assert_eq!(result.quantization.as_deref(), Some("BF16"));
    assert_eq!(result.head_count_kv, 8);
    assert_eq!((result.split_count, result.split_index), (Some(2), Some(1)));
}

#[test]
fn unknown_array_is_skipped_before_following_field() {
    let dir = tempfile::tempdir().unwrap();
    let mut bytes = dense(2);
    string(&mut bytes, "tokenizer.unknown");
    bytes.extend(9u32.to_le_bytes());
    bytes.extend(8u32.to_le_bytes());
    bytes.extend(2u64.to_le_bytes());
    string(&mut bytes, "foo");
    string(&mut bytes, "bar");
    number(&mut bytes, "llama.context_length", 8192);
    let path = dir.path().join("model.gguf");
    assert_eq!(
        inspect(write(&path, bytes)).unwrap().context_length,
        Some(8192)
    );
}

#[test]
fn unknown_numeric_key_with_known_suffix_is_ignored() {
    let dir = tempfile::tempdir().unwrap();
    let mut bytes = dense(1);
    string(&mut bytes, "unrelated.block_count");
    bytes.extend(10u32.to_le_bytes());
    bytes.extend(u64::MAX.to_le_bytes());
    let path = dir.path().join("model.gguf");
    assert_eq!(inspect(write(&path, bytes)).unwrap().block_count, 32);
}

#[test]
fn uses_explicit_attention_key_length_for_head_dimension() {
    let dir = tempfile::tempdir().unwrap();
    let mut bytes = dense(1);
    number(&mut bytes, "llama.attention.key_length", 256);
    let path = dir.path().join("model.gguf");
    assert_eq!(inspect(write(&path, bytes)).unwrap().head_dim, Some(256));
}

#[test]
fn rejects_bad_magic_truncation_and_oversized_counts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("model.gguf");
    let mut bad = dense(0);
    bad[0] = 0;
    let mut truncated = dense(0);
    truncated.pop();
    for bytes in [bad, truncated, header(u64::MAX, 0), header(0, u64::MAX)] {
        assert_eq!(
            inspect(write(&path, bytes)).unwrap_err().code,
            "gguf_invalid"
        );
    }
}

#[test]
fn inspects_sparse_100_mib_file_in_under_two_seconds() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("large.gguf");
    write(&path, dense(0));
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(100 << 20)
        .unwrap();
    let start = Instant::now();
    assert_eq!(inspect(&path).unwrap().embedding_length, 4096);
    assert!(start.elapsed() < Duration::from_secs(2));
}

#[test]
fn imports_from_any_shard_and_deduplicates_without_copying() {
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("Model-00001-of-00002.gguf");
    let second = dir.path().join("Model-00002-of-00002.gguf");
    let projector = dir.path().join("mmproj-Model.gguf");
    write(&second, dense(0));
    assert_eq!(
        import_paths(std::slice::from_ref(&second), None)
            .unwrap_err()
            .code,
        "gguf_incomplete"
    );
    write(&first, dense(0));
    write(&projector, dense(0));
    let models = import_paths(&[second, dir.path().to_path_buf()], None).unwrap();
    assert_eq!(models.len(), 1);
    assert_eq!(models[0].path, first.canonicalize().unwrap());
    assert_eq!(
        models[0].mmproj_path,
        Some(projector.canonicalize().unwrap())
    );
    assert_eq!(models[0].size_bytes, dense(0).len() as u64 * 2);
}

#[test]
fn directory_import_keeps_complete_models_when_other_shards_are_missing() {
    let dir = tempfile::tempdir().unwrap();
    write(&dir.path().join("Broken-00001-of-00002.gguf"), dense(0));
    let complete = dir.path().join("Complete.gguf");
    write(&complete, dense(0));
    let models = import_paths(&[dir.path().to_path_buf()], None).unwrap();
    assert_eq!(models.len(), 1);
    assert_eq!(models[0].path, complete.canonicalize().unwrap());
}
