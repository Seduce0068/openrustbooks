//! Android `android_main` entry point and host-side fallback.

#[cfg(not(target_os = "android"))]
use super::AndroidHostSpec;
#[cfg(target_os = "android")]
use super::MobileHostAdapter;
#[cfg(target_os = "android")]
use super::pre_mobile::GpuiPreMobileAdapter;
use super::{ANDROID_HOST_SPEC, AndroidHostError};

#[cfg(target_os = "android")]
pub fn run_android_host(app: android_activity::AndroidApp) -> Result<(), AndroidHostError> {
    GpuiPreMobileAdapter::new().prepare(&ANDROID_HOST_SPEC)?;
    gpui_mobile::android::init_logger();
    gpui_mobile::android::jni::install_panic_hook();
    let platform = gpui_mobile::android::jni::init_platform(&app);
    let shared = gpui_mobile::android::SharedPlatform::new(std::sync::Arc::clone(platform));
    gpui_mobile::gpui::Application::with_platform(shared.into_rc()).run(|_cx| {});
    Ok(())
}

/// Shared-library entry point loaded by `android-activity`.
///
/// The host validates the contract and boots the `gpui-pre-mobile` platform.
/// Concrete GPUI view rendering remains an M4 evaluation item.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "C" fn android_main(app: android_activity::AndroidApp) {
    if let Err(error) = run_android_host(app) {
        panic!("openrustbooks GPUI Android host failed: {error}");
    }
}

#[cfg(not(target_os = "android"))]
pub fn run_android_host(_spec: AndroidHostSpec) -> Result<(), AndroidHostError> {
    Err(AndroidHostError::UnsupportedPlatform {
        platform: std::env::consts::OS,
    })
}

/// Host-side entry probe; Android builds export the real `android_main` symbol.
#[cfg(not(target_os = "android"))]
pub fn android_main() -> Result<(), AndroidHostError> {
    run_android_host(ANDROID_HOST_SPEC)
}
