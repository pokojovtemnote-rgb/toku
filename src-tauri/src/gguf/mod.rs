mod reader;

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufReader};
use std::path::Path;

use serde::{Deserialize, Serialize};

use self::reader::{invalid, Reader};
use crate::error::{AppError, AppResult};

const ARCH_FIELDS: [&str; 8] = [
    ".block_count",
    ".attention.head_count",
    ".attention.head_count_kv",
    ".attention.key_length",
    ".embedding_length",
    ".context_length",
    ".expert_count",
    ".expert_used_count",
];

// llama.cpp's llama_ftype values for general.file_type, not ggml_type tensor IDs.
const LAST_FILE_TYPE: u32 = 42;

fn quantization_from_file_type(file_type: u32) -> Option<&'static str> {
    Some(match file_type {
        0 => "F32",
        1 => "F16",
        2 => "Q4_0",
        3 => "Q4_1",
        7 => "Q8_0",
        8 => "Q5_0",
        9 => "Q5_1",
        10 => "Q2_K",
        11 => "Q3_K_S",
        12 => "Q3_K_M",
        13 => "Q3_K_L",
        14 => "Q4_K_S",
        15 => "Q4_K_M",
        16 => "Q5_K_S",
        17 => "Q5_K_M",
        18 => "Q6_K",
        19 => "IQ2_XXS",
        20 => "IQ2_XS",
        21 => "Q2_K_S",
        22 => "IQ3_XS",
        23 => "IQ3_XXS",
        24 => "IQ1_S",
        25 => "IQ4_NL",
        26 => "IQ3_S",
        27 => "IQ3_M",
        28 => "IQ2_S",
        29 => "IQ2_M",
        30 => "IQ4_XS",
        31 => "IQ1_M",
        32 => "BF16",
        36 => "TQ1_0",
        37 => "TQ2_0",
        38 => "MXFP4",
        39 => "NVFP4",
        40 => "Q1_0",
        41 => "Q2_0",
        42 => "F8_E4M3",
        _ => return None,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GgufMetadata {
    pub architecture: String,
    pub name: Option<String>,
    pub block_count: u32,
    pub head_count: u32,
    pub head_count_kv: u32,
    pub head_dim: Option<u32>,
    pub embedding_length: u32,
    pub context_length: Option<u32>,
    pub expert_count: u32,
    pub expert_used_count: u32,
    pub file_type: Option<u32>,
    pub quantization: Option<String>,
    pub split_count: Option<u32>,
    pub split_index: Option<u32>,
    pub tensor_count: u64,
    pub metadata_count: u64,
    pub kind: String,
}

pub fn inspect(path: &Path) -> AppResult<GgufMetadata> {
    inspect_header(path).map_err(|error| AppError {
        code: "gguf_invalid",
        message: format!("{}: {error}", path.display()),
        retryable: false,
    })
}

fn inspect_header(path: &Path) -> io::Result<GgufMetadata> {
    let mut reader = Reader::new(BufReader::new(File::open(path)?));
    if reader.bytes::<4>()? != *b"GGUF" || !matches!(reader.u32()?, 2 | 3) {
        return Err(invalid("Неверная сигнатура или версия GGUF"));
    }
    let tensor_count = reader.u64()?;
    let metadata_count = reader.u64()?;
    if tensor_count > 262_144 || metadata_count > 65_536 {
        return Err(invalid("Слишком много тензоров или полей GGUF"));
    }
    let mut architecture = None;
    let mut name = None;
    let mut numbers = HashMap::new();
    let mut alignment = 32;
    for _ in 0..metadata_count {
        let key = reader.string(1024)?;
        let ty = reader.u32()?;
        match key.as_str() {
            "general.architecture" | "general.name" if ty == 8 => {
                let value = reader.string(16 << 20)?;
                if key == "general.architecture" {
                    architecture = Some(value);
                } else {
                    name = Some(value);
                }
            }
            "general.alignment" => alignment = narrow(reader.unsigned(ty)?)?,
            _ if numeric_key(&key) && matches!(ty, 0 | 2 | 4 | 10) => {
                numbers.insert(key, reader.unsigned(ty)?);
            }
            _ => reader.skip_value(ty, 0)?,
        }
    }
    if !alignment.is_power_of_two() {
        return Err(invalid("Неверное выравнивание GGUF"));
    }
    for _ in 0..tensor_count {
        let len = reader.u64()?;
        if len > 16 << 20 {
            return Err(invalid("Слишком длинное имя тензора GGUF"));
        }
        reader.skip(len)?;
        let dimensions = reader.u32()?;
        if !(1..=4).contains(&dimensions) {
            return Err(invalid("Неверное число измерений тензора GGUF"));
        }
        reader.skip(u64::from(dimensions) * 8 + 4)?;
        if reader.u64()? % u64::from(alignment) != 0 {
            return Err(invalid("Неверное смещение тензора GGUF"));
        }
    }
    if tensor_count != 0 {
        let alignment = u64::from(alignment);
        reader.skip((alignment - reader.offset % alignment) % alignment)?;
    }

    let architecture = architecture
        .filter(|s| !s.is_empty())
        .ok_or_else(|| invalid("Отсутствует general.architecture"))?;
    let number = |key: &str| numbers.get(key).copied().map(narrow).transpose();
    let field = |suffix| number(&format!("{architecture}{suffix}"));
    let head_count = field(".attention.head_count")?.unwrap_or(0);
    let embedding_length = field(".embedding_length")?.unwrap_or(0);
    let expert_count = field(".expert_count")?.unwrap_or(0);
    let file_type = number("general.file_type")?;
    let quantization = quantization_for_path(path, file_type);
    Ok(GgufMetadata {
        block_count: field(".block_count")?.unwrap_or(0),
        head_count,
        head_count_kv: field(".attention.head_count_kv")?.unwrap_or(head_count),
        head_dim: field(".attention.key_length")?
            .filter(|dim| *dim != 0)
            .or_else(|| {
                embedding_length
                    .checked_div(head_count)
                    .filter(|dim| *dim != 0)
            }),
        embedding_length,
        context_length: field(".context_length")?,
        expert_count,
        expert_used_count: field(".expert_used_count")?.unwrap_or(0),
        split_count: number("split.count")?,
        split_index: number("split.no")?,
        tensor_count,
        metadata_count,
        architecture,
        name,
        file_type,
        quantization,
        kind: if expert_count > 1 { "moe" } else { "dense" }.into(),
    })
}

fn narrow(value: u64) -> io::Result<u32> {
    u32::try_from(value).map_err(|_| invalid("Число GGUF не помещается в u32"))
}

fn numeric_key(key: &str) -> bool {
    matches!(key, "general.file_type" | "split.count" | "split.no")
        || ARCH_FIELDS.iter().any(|suffix| key.ends_with(suffix))
}

pub(crate) fn quantization_for_path(path: &Path, file_type: Option<u32>) -> Option<String> {
    path.file_name()
        .and_then(|name| name.to_str())
        .and_then(quantization_from_name)
        .or_else(|| {
            file_type
                .and_then(quantization_from_file_type)
                .map(str::to_owned)
        })
}

pub(crate) fn quantization_from_name(name: &str) -> Option<String> {
    let upper = name.to_ascii_uppercase();
    let boundary = |byte: u8| !byte.is_ascii_alphanumeric() && byte != b'_';
    for quant in ["Q6_K_L", "Q8_K", "Q4_K", "Q5_K", "MXFP4_MOE"]
        .into_iter()
        .chain((0..=LAST_FILE_TYPE).filter_map(quantization_from_file_type))
    {
        for (start, _) in upper.match_indices(quant) {
            let bytes = upper.as_bytes();
            let mut end = start + quant.len();
            if upper[end..].starts_with("_XL") {
                end += "_XL".len();
            }
            if (start == 0 || boundary(bytes[start - 1]))
                && (end == bytes.len() || boundary(bytes[end]))
            {
                let prefix = &upper[..start];
                let ud = prefix
                    .strip_suffix("UD-")
                    .is_some_and(|before| before.as_bytes().last().copied().map_or(true, boundary));
                let start = if ud { start - "UD-".len() } else { start };
                return Some(upper[start..end].to_owned());
            }
        }
    }
    None
}
