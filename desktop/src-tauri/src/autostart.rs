//! Start at login.
//!
//! macOS 13+ registers the app itself with SMAppService, so System Settings → Login Items shows
//! SnipDesk with its name and icon (a LaunchAgent shows a bare executable unless the app is signed
//! with a Developer ID). Older macOS, Windows and Linux use auto-launch's default entry, which
//! passes `--hidden`.

use auto_launch::{AutoLaunch, AutoLaunchBuilder};
use tauri::AppHandle;

/// Passed by the login entry so launches at login stay in the menu bar or tray.
pub const HIDDEN_FLAG: &str = "--hidden";
const APP_NAME: &str = "SnipDesk";

/// The entry used where SMAppService isn't available (and on macOS, the pre-SMAppService one).
fn agent_launcher(app: &AppHandle) -> Result<AutoLaunch, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?.display().to_string();
    // An AppImage runs from a temporary mount; start the AppImage file itself.
    let path = if cfg!(target_os = "linux") { std::env::var("APPIMAGE").unwrap_or(exe) } else { exe };
    let mut builder = AutoLaunchBuilder::new();
    builder.set_app_name(APP_NAME).set_app_path(&path).set_args(&[HIDDEN_FLAG]);
    #[cfg(target_os = "macos")]
    builder
        .set_macos_launch_mode(auto_launch::MacOSLaunchMode::LaunchAgent)
        .set_bundle_identifiers(&[app.config().identifier.as_str()]);
    #[cfg(not(target_os = "macos"))]
    let _ = app;
    builder.build().map_err(|e| e.to_string())
}

#[cfg(target_os = "macos")]
fn app_service_launcher() -> Option<AutoLaunch> {
    if !mac::has_app_service() {
        return None;
    }
    let mut builder = AutoLaunchBuilder::new();
    builder.set_app_name(APP_NAME).set_macos_launch_mode(auto_launch::MacOSLaunchMode::SMAppService);
    builder.build().ok()
}

fn launcher(app: &AppHandle) -> Result<AutoLaunch, String> {
    #[cfg(target_os = "macos")]
    if let Some(service) = app_service_launcher() {
        return Ok(service);
    }
    agent_launcher(app)
}

pub fn is_enabled(app: &AppHandle) -> bool {
    launcher(app).and_then(|l| l.is_enabled().map_err(|e| e.to_string())).unwrap_or(false)
}

pub fn set(app: &AppHandle, enabled: bool) -> Result<(), String> {
    let launcher = launcher(app)?;
    if enabled { launcher.enable() } else { launcher.disable() }.map_err(|e| e.to_string())
}

/// Keeps the login entry pointing at this copy of the app. On macOS 13+ it also replaces an
/// older LaunchAgent entry with the SMAppService one.
pub fn refresh(app: &AppHandle) {
    let result = (|| -> Result<(), String> {
        let agent = agent_launcher(app)?;
        if !agent.is_enabled().map_err(|e| e.to_string())? {
            return Ok(());
        }
        #[cfg(target_os = "macos")]
        if mac::has_app_service() {
            agent.disable().map_err(|e| e.to_string())?;
        }
        set(app, true)
    })();
    if let Err(e) = result {
        eprintln!("SnipDesk: couldn't update the login item: {e}");
    }
}

/// True when the OS started the app at login (the window then stays closed).
pub fn launched_at_login() -> bool {
    if std::env::args().any(|a| a == HIDDEN_FLAG) {
        return true;
    }
    #[cfg(target_os = "macos")]
    return mac::launched_as_login_item();
    #[cfg(not(target_os = "macos"))]
    false
}

#[cfg(target_os = "macos")]
mod mac {
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2_foundation::{NSAppleEventDescriptor, NSAppleEventManager, NSOperatingSystemVersion, NSProcessInfo};

    /// `keyAEPropData` and `keyAELaunchedAsLogInItem` from the Apple Event Manager.
    const KEY_AE_PROP_DATA: u32 = u32::from_be_bytes(*b"prdt");
    const KEY_AE_LAUNCHED_AS_LOGIN_ITEM: u32 = u32::from_be_bytes(*b"lgit");
    const APP_SERVICE_MACOS: isize = 13;

    pub fn has_app_service() -> bool {
        let version = NSOperatingSystemVersion { majorVersion: APP_SERVICE_MACOS, minorVersion: 0, patchVersion: 0 };
        NSProcessInfo::processInfo().isOperatingSystemAtLeastVersion(version)
    }

    /// Reads the launch Apple event, which macOS marks when it opens a login item.
    pub fn launched_as_login_item() -> bool {
        let Some(event) = NSAppleEventManager::sharedAppleEventManager().currentAppleEvent() else {
            return false;
        };
        // SAFETY: `paramDescriptorForKeyword:` takes an AEKeyword (a 32-bit code) and returns an
        // optional NSAppleEventDescriptor, matching the declared argument and return types.
        let param: Option<Retained<NSAppleEventDescriptor>> =
            unsafe { msg_send![&*event, paramDescriptorForKeyword: KEY_AE_PROP_DATA] };
        param.is_some_and(|p| p.enumCodeValue() == KEY_AE_LAUNCHED_AS_LOGIN_ITEM)
    }
}
