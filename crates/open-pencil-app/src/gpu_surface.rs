//! Selection of the Slint backend shared by the app and the future GPU canvas surface.
//!
//! All access to Slint's unstable WGPU 30 API stays in this module so a Slint or wgpu upgrade
//! only changes one file.

use slint::PlatformError;

/// Selects Slint's WGPU 30 backend when the `wgpu` feature is enabled, or the default backend
/// otherwise.
#[cfg(feature = "wgpu")]
pub fn configure_backend() -> Result<(), PlatformError> {
    let mut settings = slint::wgpu_30::WGPUSettings::default();
    settings.power_preference = slint::wgpu_30::wgpu::PowerPreference::from_env()
        .unwrap_or(slint::wgpu_30::wgpu::PowerPreference::HighPerformance);
    let configuration = slint::wgpu_30::WGPUConfiguration::Automatic(settings);
    match slint::BackendSelector::new()
        .require_wgpu_30(configuration)
        .select()
    {
        Ok(()) => Ok(()),
        Err(gpu_error) => {
            eprintln!(
                "OpenPencil: WGPU backend unavailable ({gpu_error}); falling back to the default Slint backend"
            );
            match slint::BackendSelector::new().select() {
                Ok(()) => Ok(()),
                Err(default_error) => Err(PlatformError::Other(format!(
                    "WGPU backend failed: {gpu_error}; default backend failed: {default_error}"
                ))),
            }
        }
    }
}

/// Selects Slint's default backend when the `wgpu` feature is disabled.
#[cfg(not(feature = "wgpu"))]
pub fn configure_backend() -> Result<(), PlatformError> {
    slint::BackendSelector::new().select()
}
