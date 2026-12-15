//! Keep the system awake while audio is playing.

use windows::Win32::System::Power::{
    ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
};

/// Thread-scoped execution state. Must be called from the UI thread, which
/// stays alive for the whole application lifetime.
pub fn set_keep_awake(keep: bool) {
    let flags = if keep {
        ES_CONTINUOUS | ES_SYSTEM_REQUIRED
    } else {
        ES_CONTINUOUS
    };
    unsafe {
        let _ = SetThreadExecutionState(flags);
    }
}
