//! Android `android_main` entry point and host-side fallback.

#[cfg(not(target_os = "android"))]
use super::AndroidHostSpec;
#[cfg(target_os = "android")]
use super::MobileHostAdapter;
#[cfg(target_os = "android")]
use super::pre_mobile::GpuiPreMobileAdapter;
use super::{ANDROID_HOST_SPEC, AndroidHostError};

#[cfg(target_os = "android")]
static ANDROID_MAIN_ENTERED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

#[cfg(target_os = "android")]
pub fn run_android_host(app: android_activity::AndroidApp) -> Result<(), AndroidHostError> {
    if ANDROID_MAIN_ENTERED.swap(true, std::sync::atomic::Ordering::AcqRel) {
        // gpui-pre binds App state to the first android_main thread per process.
        // Returning cleanly prevents a SIGABRT panic if Android invokes android_main
        // a second time before the process restarts.
        return Ok(());
    }
    GpuiPreMobileAdapter::new().prepare(&ANDROID_HOST_SPEC)?;
    gpui_mobile::android::init_logger();
    gpui_mobile::android::jni::install_panic_hook();
    let platform = gpui_mobile::android::jni::init_platform(&app);
    let _ = crate::mobile::jni_bridge::global_bridge();
    let persistence_path = app
        .internal_data_path()
        .map(|dir| crate::persistence::state_path_in_dir(&dir));
    let shared = gpui_mobile::android::SharedPlatform::new(std::sync::Arc::clone(platform));
    gpui_mobile::gpui::Application::with_platform(shared.into_rc()).run(move |cx| {
        if let Err(error) = crate::ui::gpui_view::open_root_window(cx, persistence_path.clone()) {
            panic!("openrustbooks GPUI Android root view failed: {error}");
        }
    });
    Ok(())
}

/// Shared-library entry point loaded by `android-activity`.
///
/// The host validates the contract, boots the `gpui-pre-mobile` platform, and
/// opens the GPUI root view wired to `AppViewModel` and the JNI bridge queue.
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
