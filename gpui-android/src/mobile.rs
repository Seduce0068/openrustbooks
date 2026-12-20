//! Adapter boundary for the GPUI Android host integration.
//!
//! The `mobile` feature enables `gpui-pre-mobile` only on Android targets.
//! Host CI builds and tests the adapter contract without Android SDK/NDK or
//! experimental GPUI snapshots, while `src/mobile/pre_mobile.rs` owns the
//! target-specific connection and `src/mobile/entry.rs` provides the
//! `android_main` entry point.
//!
//! M3 adds two host-testable Android system boundaries:
//! - [`insets`]: Android 15+ edge-to-edge [`WindowInsets`] validation and
//!   safe-area content sizing.
//! - [`saf`]: SAF document picker result validation (content URI, extension,
//!   size ceiling, and path traversal rejection).

use crate::{ANDROID_NATIVE_LIBRARY, ANDROID_PACKAGE_ID};
use std::fmt;

pub mod entry;
pub mod insets;
pub mod jni_bridge;
pub mod pre_mobile;
pub mod saf;

pub use entry::android_main;
pub use insets::{InsetsError, RawWindowInsets, SafeAreaPadding, ViewportSize, WindowInsets};
pub use jni_bridge::{
    BridgeError, BridgeEvent, BridgeSnapshot, JniBridge, MAX_PENDING_BRIDGE_EVENTS,
    MAX_SHARED_TEXT_BYTES, SharedTextError, UNKNOWN_SAF_SIZE, global_bridge,
};
pub use pre_mobile::GpuiPreMobileAdapter;
pub use saf::{
    ALLOWED_DOCUMENT_EXTENSIONS, MAX_SAF_DOCUMENT_BYTES, SafDocumentSelection, SafError,
    ValidatedSafDocument, validate_saf_byte_len, validate_saf_selection,
};

/// Android API level supported by the chosen mobile platform candidate.
pub const ANDROID_MIN_API_LEVEL: u32 = 26;

/// Static Android host contract shared with the manifest and Gradle config.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AndroidHostSpec {
    pub package_id: &'static str,
    pub native_library: &'static str,
    pub min_api_level: u32,
}

pub const ANDROID_HOST_SPEC: AndroidHostSpec = AndroidHostSpec {
    package_id: ANDROID_PACKAGE_ID,
    native_library: ANDROID_NATIVE_LIBRARY,
    min_api_level: ANDROID_MIN_API_LEVEL,
};

/// Errors surfaced before or during the GPUI Android host startup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AndroidHostError {
    SpecMismatch {
        field: &'static str,
        expected: &'static str,
        actual: String,
    },
    UnsupportedPlatform {
        platform: &'static str,
    },
    PlatformInit(String),
}

impl fmt::Display for AndroidHostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SpecMismatch {
                field,
                expected,
                actual,
            } => write!(
                f,
                "Android host spec mismatch for {field}: expected {expected}, got {actual}"
            ),
            Self::UnsupportedPlatform { platform } => {
                write!(f, "GPUI Android host is unavailable on {platform}")
            }
            Self::PlatformInit(message) => {
                write!(f, "GPUI Android platform init failed: {message}")
            }
        }
    }
}

impl std::error::Error for AndroidHostError {}

/// Validate the static host contract shared by manifest and Gradle metadata.
pub fn validate_host_spec(spec: &AndroidHostSpec) -> Result<(), AndroidHostError> {
    if spec.package_id != ANDROID_PACKAGE_ID {
        return Err(AndroidHostError::SpecMismatch {
            field: "package_id",
            expected: ANDROID_PACKAGE_ID,
            actual: spec.package_id.to_string(),
        });
    }
    if spec.native_library != ANDROID_NATIVE_LIBRARY {
        return Err(AndroidHostError::SpecMismatch {
            field: "native_library",
            expected: ANDROID_NATIVE_LIBRARY,
            actual: spec.native_library.to_string(),
        });
    }
    if spec.min_api_level < ANDROID_MIN_API_LEVEL {
        return Err(AndroidHostError::SpecMismatch {
            field: "min_api_level",
            expected: "26+",
            actual: spec.min_api_level.to_string(),
        });
    }
    Ok(())
}

/// Seam implemented by the M2 GPUI Android platform adapter.
pub trait MobileHostAdapter {
    type Error;

    fn prepare(&self, spec: &AndroidHostSpec) -> Result<(), Self::Error>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_spec_matches_android_package_contract() {
        assert_eq!(ANDROID_HOST_SPEC.package_id, "com.openrustbooks.gpui");
        assert_eq!(
            ANDROID_HOST_SPEC.native_library,
            "openrustbooks_gpui_android"
        );
        assert_eq!(ANDROID_HOST_SPEC.min_api_level, 26);
        assert_eq!(validate_host_spec(&ANDROID_HOST_SPEC), Ok(()));
    }

    #[test]
    fn host_spec_validation_rejects_mismatches() {
        let wrong_package = AndroidHostSpec {
            package_id: "com.openrustbooks.app",
            ..ANDROID_HOST_SPEC
        };
        assert!(matches!(
            validate_host_spec(&wrong_package),
            Err(AndroidHostError::SpecMismatch {
                field: "package_id",
                ..
            })
        ));

        let wrong_library = AndroidHostSpec {
            native_library: "other",
            ..ANDROID_HOST_SPEC
        };
        assert!(matches!(
            validate_host_spec(&wrong_library),
            Err(AndroidHostError::SpecMismatch {
                field: "native_library",
                ..
            })
        ));

        let low_api = AndroidHostSpec {
            min_api_level: 25,
            ..ANDROID_HOST_SPEC
        };
        assert!(matches!(
            validate_host_spec(&low_api),
            Err(AndroidHostError::SpecMismatch {
                field: "min_api_level",
                ..
            })
        ));
        let newer_api = AndroidHostSpec {
            min_api_level: 31,
            ..ANDROID_HOST_SPEC
        };
        assert_eq!(validate_host_spec(&newer_api), Ok(()));
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn host_entry_rejects_unavailable_platform() {
        assert!(matches!(
            android_main(),
            Err(AndroidHostError::UnsupportedPlatform { .. })
        ));
    }
}
