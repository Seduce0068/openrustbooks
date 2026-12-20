//! Storage Access Framework (SAF) document picker result boundary.
//!
//! Android's `ACTION_OPEN_DOCUMENT` picker returns a content URI and display
//! metadata. Before the host opens and imports the document, it passes the
//! selection through [`validate_saf_selection`]; after reading bytes it should
//! also enforce [`validate_saf_byte_len`]. Validation rejects foreign URI
//! schemes, path traversal attempts (including percent-encoded forms),
//! non-EPUB extensions, and oversized documents, all without requiring an
//! Android device.

use crate::MAX_INPUT_BYTES;
use std::fmt;

pub const ALLOWED_DOCUMENT_EXTENSIONS: &[&str] = &["epub"];
pub const MAX_SAF_DOCUMENT_BYTES: u64 = MAX_INPUT_BYTES;

/// Document picker result forwarded from the Android activity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SafDocumentSelection {
    pub uri: String,
    pub display_name: String,
    /// Declared size when the SAF provider returned `OpenableColumns.SIZE`.
    pub size_bytes: Option<u64>,
}

impl SafDocumentSelection {
    pub fn validate(&self) -> Result<ValidatedSafDocument, SafError> {
        validate_saf_selection(self)
    }
}

/// Document selection that passed all boundary checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedSafDocument {
    pub uri: String,
    pub display_name: String,
    pub extension: &'static str,
    pub size_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SafError {
    EmptyUri,
    UnsupportedUriScheme,
    InvalidUri,
    EmptyDisplayName,
    InvalidDisplayName,
    PathTraversal,
    MissingExtension,
    UnsupportedExtension,
    TooLarge { size: u64, limit: u64 },
}

impl fmt::Display for SafError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyUri => write!(f, "SAF document URI is empty"),
            Self::UnsupportedUriScheme => {
                write!(f, "SAF document URI must use the content:// scheme")
            }
            Self::InvalidUri => write!(f, "SAF document URI contains invalid characters"),
            Self::EmptyDisplayName => write!(f, "SAF document display name is empty"),
            Self::InvalidDisplayName => {
                write!(f, "SAF document display name contains invalid characters")
            }
            Self::PathTraversal => write!(f, "SAF document path traversal was rejected"),
            Self::MissingExtension => write!(f, "SAF document has no file extension"),
            Self::UnsupportedExtension => {
                write!(f, "SAF document extension is not allowed for EPUB import")
            }
            Self::TooLarge { size, limit } => {
                write!(f, "SAF document size {size} exceeds limit {limit}")
            }
        }
    }
}

impl std::error::Error for SafError {}

/// Validate a picker result for EPUB import.
pub fn validate_saf_selection(
    selection: &SafDocumentSelection,
) -> Result<ValidatedSafDocument, SafError> {
    validate_saf_uri(&selection.uri)?;
    validate_display_name(&selection.display_name)?;
    let extension = validate_extension(&selection.display_name)?;
    if let Some(size) = selection.size_bytes {
        validate_saf_byte_len(size)?;
    }
    Ok(ValidatedSafDocument {
        uri: selection.uri.clone(),
        display_name: selection.display_name.clone(),
        extension,
        size_bytes: selection.size_bytes,
    })
}

/// Enforce the byte-size ceiling after the document is actually read.
pub fn validate_saf_byte_len(len: u64) -> Result<(), SafError> {
    if len > MAX_SAF_DOCUMENT_BYTES {
        return Err(SafError::TooLarge {
            size: len,
            limit: MAX_SAF_DOCUMENT_BYTES,
        });
    }
    Ok(())
}

fn validate_saf_uri(uri: &str) -> Result<(), SafError> {
    if uri.is_empty() {
        return Err(SafError::EmptyUri);
    }
    if !uri.starts_with("content://") {
        return Err(SafError::UnsupportedUriScheme);
    }
    if uri
        .chars()
        .any(|character| character.is_control() || character.is_whitespace())
    {
        return Err(SafError::InvalidUri);
    }
    if has_path_traversal(uri) {
        return Err(SafError::PathTraversal);
    }
    Ok(())
}

fn validate_display_name(display_name: &str) -> Result<(), SafError> {
    if display_name.trim().is_empty() {
        return Err(SafError::EmptyDisplayName);
    }
    if display_name
        .chars()
        .any(|character| character.is_control() || character == '/' || character == '\\')
    {
        return Err(SafError::InvalidDisplayName);
    }
    if has_path_traversal(display_name) {
        return Err(SafError::PathTraversal);
    }
    Ok(())
}

fn validate_extension(display_name: &str) -> Result<&'static str, SafError> {
    let Some((stem, extension)) = display_name.rsplit_once('.') else {
        return Err(SafError::MissingExtension);
    };
    if stem.is_empty() || extension.is_empty() {
        return Err(SafError::MissingExtension);
    }
    ALLOWED_DOCUMENT_EXTENSIONS
        .iter()
        .copied()
        .find(|allowed| extension.eq_ignore_ascii_case(allowed))
        .ok_or(SafError::UnsupportedExtension)
}

fn has_path_traversal(raw: &str) -> bool {
    let decoded = percent_decode(raw);
    [raw, decoded.as_str()].iter().any(|candidate| {
        if candidate.contains('\\') || candidate.contains('\0') {
            return true;
        }
        candidate.split('/').any(|segment| segment == "..")
    })
}

fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let (Some(high), Some(low)) =
                (hex_value(bytes[index + 1]), hex_value(bytes[index + 2]))
        {
            decoded.push((high << 4) | low);
            index += 3;
            continue;
        }
        decoded.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn selection(uri: &str, name: &str, size: Option<u64>) -> SafDocumentSelection {
        SafDocumentSelection {
            uri: uri.to_string(),
            display_name: name.to_string(),
            size_bytes: size,
        }
    }

    #[test]
    fn valid_epub_selection_passes_and_keeps_metadata() {
        let selected = selection(
            "content://com.example.provider/documents/book-1",
            "sample-book.epub",
            Some(1024),
        );
        let validated = validate_saf_selection(&selected).expect("valid selection");
        assert_eq!(validated.uri, selected.uri);
        assert_eq!(validated.display_name, "sample-book.epub");
        assert_eq!(validated.extension, "epub");
        assert_eq!(validated.size_bytes, Some(1024));

        let uppercase = selection("content://provider/document/1", "BOOK.EPUB", None);
        assert_eq!(uppercase.validate().unwrap().extension, "epub");
        assert!(
            validate_saf_selection(&selection(
                "content://provider/document/1",
                "book.epub",
                Some(MAX_SAF_DOCUMENT_BYTES),
            ))
            .is_ok()
        );
    }

    #[test]
    fn rejects_unsupported_extensions_and_missing_extension() {
        for name in ["book.pdf", "book.zip", "book.txt", "book", "book.", ".epub"] {
            let result =
                validate_saf_selection(&selection("content://provider/document/1", name, None));
            assert!(
                matches!(
                    result,
                    Err(SafError::MissingExtension | SafError::UnsupportedExtension)
                ),
                "expected extension rejection for {name}, got {result:?}"
            );
        }
    }

    #[test]
    fn rejects_oversized_declared_and_actual_bytes() {
        assert_eq!(
            validate_saf_selection(&selection(
                "content://provider/document/1",
                "book.epub",
                Some(MAX_SAF_DOCUMENT_BYTES + 1),
            )),
            Err(SafError::TooLarge {
                size: MAX_SAF_DOCUMENT_BYTES + 1,
                limit: MAX_SAF_DOCUMENT_BYTES,
            })
        );
        assert!(validate_saf_byte_len(MAX_SAF_DOCUMENT_BYTES).is_ok());
        assert!(matches!(
            validate_saf_byte_len(MAX_SAF_DOCUMENT_BYTES + 1),
            Err(SafError::TooLarge { .. })
        ));
    }

    #[test]
    fn rejects_path_traversal_and_foreign_uri_schemes() {
        for name in [
            "../evil.epub",
            "dir/evil.epub",
            "dir\\evil.epub",
            "..",
            "a\0.epub",
        ] {
            let result =
                validate_saf_selection(&selection("content://provider/document/1", name, None));
            assert!(
                matches!(
                    result,
                    Err(SafError::PathTraversal | SafError::InvalidDisplayName)
                ),
                "expected traversal rejection for {name:?}, got {result:?}"
            );
        }
        for uri in [
            "content://provider/../evil.epub",
            "content://provider/document/..",
            "content://provider/%2e%2e/evil.epub",
            "content://provider/%2E%2E%2Fevil.epub",
            "content://provider/dir\\evil.epub",
        ] {
            assert!(
                matches!(
                    validate_saf_selection(&selection(uri, "book.epub", None)),
                    Err(SafError::PathTraversal | SafError::InvalidUri)
                ),
                "expected traversal rejection for {uri}"
            );
        }
        for uri in [
            "",
            "file:///sdcard/book.epub",
            "https://example.invalid/book.epub",
            "/sdcard/book.epub",
        ] {
            let result = validate_saf_selection(&selection(uri, "book.epub", None));
            assert!(matches!(
                result,
                Err(SafError::EmptyUri | SafError::UnsupportedUriScheme)
            ));
        }
        assert!(matches!(
            validate_saf_selection(&selection(
                "content://provider/document with space",
                "book.epub",
                None
            )),
            Err(SafError::InvalidUri)
        ));
    }

    #[test]
    fn rejects_empty_or_control_display_names() {
        assert!(matches!(
            validate_saf_selection(&selection("content://provider/1", "", None)),
            Err(SafError::EmptyDisplayName)
        ));
        assert!(matches!(
            validate_saf_selection(&selection("content://provider/1", " \t ", None)),
            Err(SafError::EmptyDisplayName)
        ));
        assert!(matches!(
            validate_saf_selection(&selection("content://provider/1", "bad\n.epub", None)),
            Err(SafError::InvalidDisplayName)
        ));
    }
}
