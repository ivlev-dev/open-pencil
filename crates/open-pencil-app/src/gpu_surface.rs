//! Selection of the Slint backend shared by the app and the future GPU canvas surface.
//!
//! All access to Slint's unstable WGPU 30 API stays in this module so a Slint or wgpu upgrade
//! only changes one file.

use slint::PlatformError;

/// Selects Slint's WGPU 30 backend when the `wgpu` feature is enabled, or the default backend
/// otherwise.
#[cfg(feature = "wgpu")]
pub fn configure_backend() -> Result<(), PlatformError> {
    slint::BackendSelector::new()
        .require_wgpu_30(slint::wgpu_30::WGPUConfiguration::default())
        .select()
}

/// Selects Slint's default backend when the `wgpu` feature is disabled.
#[cfg(not(feature = "wgpu"))]
pub fn configure_backend() -> Result<(), PlatformError> {
    slint::BackendSelector::new().select()
}
