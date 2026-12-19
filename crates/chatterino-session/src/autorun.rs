//! `autorun` ("Start with Windows"): `isRegisteredForStartup` and
//! `setRegisteredForStartup` from `util/WindowsHelper.cpp`.

/// The value under the `Run` key. C++ Chatterino uses "Chatterino"; this
/// app is its own program, so both can start with Windows.
#[cfg(windows)]
const VALUE: &str = "Rusterino";
#[cfg(windows)]
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

/// Whether the app starts with Windows.
#[cfg(windows)]
pub fn is_registered() -> bool {
    windows_registry::CURRENT_USER
        .open(RUN_KEY)
        .and_then(|k| k.get_string(VALUE))
        .is_ok_and(|v| !v.is_empty())
}

/// Makes the app start with Windows, or stop doing so. Returns whether
/// that worked.
#[cfg(windows)]
pub fn set_registered(on: bool) -> bool {
    let Ok(key) = windows_registry::CURRENT_USER.create(RUN_KEY) else {
        tracing::warn!("could not open the startup programs key");
        return false;
    };
    let result = if on {
        match std::env::current_exe() {
            Ok(exe) => key.set_string(VALUE, format!("\"{}\"", exe.display())),
            Err(err) => {
                tracing::warn!("could not find the app's path: {err}");
                return false;
            }
        }
    } else {
        key.remove_value(VALUE)
    };
    if let Err(err) = &result {
        tracing::warn!("could not change starting with Windows: {err}");
    }
    result.is_ok()
}

#[cfg(not(windows))]
pub fn is_registered() -> bool {
    false
}

#[cfg(not(windows))]
pub fn set_registered(_on: bool) -> bool {
    false
}
