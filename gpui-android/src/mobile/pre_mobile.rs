//! `gpui-pre-mobile` connection layer for the GPUI Android host.
//!
//! The dependency is enabled only for Android targets behind the `mobile`
//! feature. Host builds still exercise [`GpuiPreMobileAdapter`] through the
//! UI-independent [`MobileHostAdapter`] contract.

use super::{
    ANDROID_HOST_SPEC, AndroidHostError, AndroidHostSpec, MobileHostAdapter, validate_host_spec,
};

/// Package version pinned in `Cargo.toml` for the Android host platform.
pub const GPUI_PRE_MOBILE_VERSION: &str = "0.1.0";

/// Package version of the GPUI snapshot paired with `gpui-pre-mobile`.
pub const GPUI_PRE_VERSION: &str = "0.3.5";

/// Adapter that validates the host contract before initializing
/// `gpui-pre-mobile` on Android.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpuiPreMobileAdapter {
    spec: AndroidHostSpec,
}

impl GpuiPreMobileAdapter {
    pub const fn new() -> Self {
        Self {
            spec: ANDROID_HOST_SPEC,
        }
    }

    pub const fn spec(&self) -> AndroidHostSpec {
        self.spec
    }
}

impl Default for GpuiPreMobileAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl MobileHostAdapter for GpuiPreMobileAdapter {
    type Error = AndroidHostError;

    fn prepare(&self, spec: &AndroidHostSpec) -> Result<(), Self::Error> {
        validate_host_spec(spec)?;
        #[cfg(target_os = "android")]
        {
            debug_assert!(gpui_mobile::target_platform().is_android());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adapter_prepares_the_declared_host_spec() {
        let adapter = GpuiPreMobileAdapter::new();
        assert_eq!(adapter.spec(), ANDROID_HOST_SPEC);
        assert_eq!(adapter.prepare(&adapter.spec()), Ok(()));
        assert_eq!(GpuiPreMobileAdapter::default(), adapter);
        assert_eq!(GPUI_PRE_MOBILE_VERSION, "0.1.0");
        assert_eq!(GPUI_PRE_VERSION, "0.3.5");
    }

    #[test]
    fn adapter_rejects_a_foreign_package_id() {
        let adapter = GpuiPreMobileAdapter::default();
        let foreign = AndroidHostSpec {
            package_id: "com.openrustbooks.app",
            ..ANDROID_HOST_SPEC
        };
        assert!(matches!(
            adapter.prepare(&foreign),
            Err(AndroidHostError::SpecMismatch { .. })
        ));
    }
}
