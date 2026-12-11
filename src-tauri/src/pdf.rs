use lopdf::{Document, LoadOptions};
use serde::Serialize;
use tauri::ipc::{InvokeBody, Request};
use tokio::sync::Semaphore;

use crate::error::{AppError, AppResult};

const MAX_FILE_BYTES: usize = 25 * 1024 * 1024;
const MAX_STREAM_BYTES: usize = 8 * 1024 * 1024;
pub(crate) const MAX_PAGES: u32 = 100;
pub(crate) const MAX_TEXT_BYTES: usize = 48 * 1024;

static PDF_WORKERS: Semaphore = Semaphore::const_new(2);

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PdfText {
    pub text: String,
    pub page_count: u32,
    pub truncated: bool,
}

#[tauri::command]
pub(crate) async fn pdf_extract(request: Request<'_>) -> AppResult<PdfText> {
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err(invalid());
    };
    check_size(bytes)?;
    let permit = PDF_WORKERS.try_acquire().map_err(|_| {
        AppError::new(
            "pdf_busy",
            "Too many PDF files are being read at once",
            true,
        )
    })?;
    let bytes = bytes.clone();
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        extract(&bytes)
    })
    .await
    .map_err(|_| invalid())?
}

fn invalid() -> AppError {
    AppError::new("pdf_invalid", "Could not read the PDF document", false)
}

fn encrypted() -> AppError {
    AppError::new("pdf_encrypted", "Encrypted PDFs are not supported", false)
}

fn check_size(bytes: &[u8]) -> AppResult<()> {
    if bytes.len() > MAX_FILE_BYTES {
        return Err(AppError::new(
            "pdf_too_large",
            "The PDF must be at most 25 MiB",
            false,
        ));
    }
    Ok(())
}

fn extract(bytes: &[u8]) -> AppResult<PdfText> {
    let options = LoadOptions {
        strict: true,
        max_decompressed_size: Some(MAX_STREAM_BYTES),
        ..Default::default()
    };
    let document =
        Document::load_mem_with_options(bytes, options).map_err(|error| match error {
            lopdf::Error::Decryption(_)
            | lopdf::Error::InvalidPassword
            | lopdf::Error::UnsupportedSecurityHandler(_) => encrypted(),
            _ => invalid(),
        })?;
    if document.trailer.has(b"Encrypt") || document.was_encrypted() {
        return Err(encrypted());
    }
    let page_count = document.page_iter().take(MAX_PAGES as usize + 1).count() as u32;
    if page_count > MAX_PAGES {
        return Err(AppError::new(
            "pdf_too_many_pages",
            "The PDF must have at most 100 pages",
            false,
        ));
    }

    let mut text = String::new();
    let mut truncated = false;
    for page in 1..=page_count {
        let mut page_text = document
            .extract_text_with_limit(&[page], MAX_STREAM_BYTES)
            .map_err(|_| invalid())?;
        page_text.retain(|character| character != '\0');
        let page_text = page_text.trim();
        if page_text.is_empty() {
            continue;
        }
        let separator = if text.is_empty() { "" } else { "\n\n" };
        let available = MAX_TEXT_BYTES.saturating_sub(text.len() + separator.len());
        let mut end = page_text.len().min(available);
        while !page_text.is_char_boundary(end) {
            end -= 1;
        }
        if end > 0 {
            text.push_str(separator);
            text.push_str(&page_text[..end]);
        }
        if end < page_text.len() {
            truncated = true;
            break;
        }
    }

    if text.is_empty() {
        return Err(AppError::new(
            "pdf_no_text",
            "The PDF has no text layer. Scans require OCR",
            false,
        ));
    }
    Ok(PdfText {
        text,
        page_count,
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use lopdf::content::{Content, Operation};
    use lopdf::{dictionary, EncryptionState, EncryptionVersion, Object, Permissions, Stream};

    use super::*;

    fn document(pages: &[&[u8]]) -> Document {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let font = doc.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "Type1",
            "BaseFont" => "Helvetica", "Encoding" => "WinAnsiEncoding",
        });
        let mut kids = Vec::<Object>::new();
        for text in pages {
            let content = Content {
                operations: vec![
                    Operation::new("BT", Vec::new()),
                    Operation::new("Tf", vec!["F1".into(), 14.into()]),
                    Operation::new("Tj", vec![Object::string_literal(*text)]),
                    Operation::new("ET", Vec::new()),
                ],
            };
            let stream = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
            kids.push(
                doc.add_object(dictionary! {
                    "Type" => "Page", "Parent" => pages_id, "Contents" => stream,
                })
                .into(),
            );
        }
        doc.objects.insert(
            pages_id,
            dictionary! {
                "Type" => "Pages",
                "Count" => pages.len() as i64,
                "Kids" => kids,
                "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } },
                "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
            }
            .into(),
        );
        let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        doc.trailer.set("Root", catalog);
        doc.trailer.set(
            "ID",
            vec![
                Object::string_literal("fixture-file-id"),
                Object::string_literal("fixture-file-id"),
            ],
        );
        doc
    }

    fn pdf_bytes(mut doc: Document) -> Vec<u8> {
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        bytes
    }

    #[test]
    fn valid_pdf_extracts_text_and_counts_blank_pages() {
        let doc = pdf_bytes(document(&[b"First page", b"", b"Third page"]));
        let result = extract(&doc).unwrap();
        assert_eq!(result.page_count, 3);
        assert_eq!(result.text, "First page\n\nThird page");
        assert!(!result.truncated);
    }

    #[test]
    fn distinguishes_corrupt_blank_and_password_protected_files() {
        assert_eq!(
            extract(b"%PDF-1.6\ninvalid").unwrap_err().code,
            "pdf_invalid"
        );
        assert_eq!(
            extract(&pdf_bytes(document(&[b"  "]))).unwrap_err().code,
            "pdf_no_text"
        );
        let mut doc = document(&[b"Hidden"]);
        let state = EncryptionState::try_from(EncryptionVersion::V1 {
            document: &doc,
            owner_password: "owner-fixture",
            user_password: "user-fixture",
            permissions: Permissions::default(),
        })
        .unwrap();
        doc.encrypt(&state).unwrap();
        assert_eq!(extract(&pdf_bytes(doc)).unwrap_err().code, "pdf_encrypted");
    }

    #[test]
    fn output_truncates_at_the_utf8_boundary() {
        let mut source = vec![b'x'];
        source.extend(vec![0xe9; MAX_TEXT_BYTES]);
        let result = extract(&pdf_bytes(document(&[&source, b"Later page"]))).unwrap();
        assert!(result.truncated);
        assert_eq!(result.page_count, 2);
        assert_eq!(result.text.len(), MAX_TEXT_BYTES - 1);
        assert!(result.text.ends_with('\u{e9}'));
        assert!(!result.text.contains("Later page"));
    }

    #[test]
    fn file_and_page_limit_boundaries() {
        let bytes = vec![0; MAX_FILE_BYTES + 1];
        assert!(check_size(&bytes[..MAX_FILE_BYTES]).is_ok());
        assert_eq!(check_size(&bytes).unwrap_err().code, "pdf_too_large");
        let mut pages = vec![&b"text"[..]; MAX_PAGES as usize];
        assert!(extract(&pdf_bytes(document(&pages))).is_ok());
        pages.push(b"Too many");
        assert_eq!(
            extract(&pdf_bytes(document(&pages))).unwrap_err().code,
            "pdf_too_many_pages"
        );
    }
}
