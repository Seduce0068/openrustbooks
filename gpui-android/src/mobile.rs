//! Adapter boundary for the M2 GPUI Android host integration.
//!
//! M1 intentionally keeps `gpui-pre-mobile` out of the default build so host
//! CI stays independent of Android SDK/NDK and experimental GPUI snapshots.
//! M2 wires the crate behind the `mobile` feature described in README / ADR-0372.

use crate::{ANDROID_NATIVE_LIBRARY, ANDROID_PACKAGE_ID};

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
    }
}
