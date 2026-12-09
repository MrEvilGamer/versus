//! The layer's own display-awake request for a running title: as on the
//! console, the host's screen stays on for the whole session, not left to
//! the host's screen timeout while a title idles (a loading screen, a pause
//! menu, a cutscene). The title's own deferrals are separate requests of
//! the `larp-hle` `display` shell, taken per title ask; this one spans the
//! session.

use std::sync::Mutex;

use windows_sys::Win32::System::Power::{
    PowerClearRequest, PowerCreateRequest, PowerRequestDisplayRequired, PowerSetRequest,
};
use windows_sys::Win32::System::Threading::{
    POWER_REQUEST_CONTEXT_SIMPLE_STRING, REASON_CONTEXT,
};

/// The session's request: the `PowerCreateRequest` handle and how many
/// guards hold it, `None` while none is held.
static SESSION: Mutex<Option<(usize, usize)>> = Mutex::new(None);

/// The layer's `PowerRequestDisplayRequired` for a title session: while a
/// guard is held, the host's screen is kept on. The request is made once per
/// process and reference-counted: a nested `acquire` while one is held joins
/// it (a live guard of its own, not a second request) and only the final
/// guard's drop clears and closes it — dropping one guard while another is
/// still alive keeps the request active. Under Wine there is no host to keep
/// awake, so `acquire` returns `None` (as on a failed request: the host's
/// own screen timeout then rules, the run is unchanged).
pub struct Guard {
    handle: Option<usize>,
}

impl Drop for Guard {
    fn drop(&mut self) {
        let Some(handle) = self.handle.take() else {
            return;
        };
        // A panic here would happen inside `drop` and abort, so a poisoned
        // lock (a guard dropped while holding it) is recovered.
        let mut session = SESSION.lock().unwrap_or_else(|e| e.into_inner());
        // This guard's handle is the shared request: release its hold, and
        // only the guard that brings the count to zero clears and closes it.
        let Some((stored, count)) = session.as_mut() else {
            return;
        };
        if *stored != handle || *count == 0 {
            return;
        }
        *count -= 1;
        if *count == 0 {
            *session = None;
            // SAFETY: the request we made in `acquire`; the system counts
            // our clear against its own, and the handle was not handed out.
            unsafe {
                PowerClearRequest(handle as *mut std::ffi::c_void, PowerRequestDisplayRequired);
                windows_sys::Win32::Foundation::CloseHandle(handle as *mut std::ffi::c_void);
            }
            tracing::debug!("display awake: the session's request is cleared (no guard holds it)");
        }
    }
}

/// The session's request, made once per process and shared by every nested
/// `acquire`; `None` under Wine or on a failed creation.
pub fn acquire() -> Option<Guard> {
    if crate::host::on_wine() {
        tracing::debug!("display awake: no request under Wine");
        return None;
    }
    let mut session = SESSION.lock().unwrap();
    if let Some((handle, count)) = session.as_mut() {
        // A guard already holds the request: this one joins it, so it is
        // cleared only when the last guard is dropped.
        *count += 1;
        tracing::debug!("display awake: the session's request is shared by {count} guards");
        return Some(Guard {
            handle: Some(*handle),
        });
    }
    let mut reason: Vec<u16> = "larp title session\0".encode_utf16().collect();
    let mut context = REASON_CONTEXT {
        Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
        ..Default::default()
    };
    context.Reason.SimpleReasonString = reason.as_mut_ptr();
    // SAFETY: a plain context; the call copies its reason string.
    let handle = unsafe { PowerCreateRequest(&context) };
    if handle as usize == usize::MAX {
        // SAFETY: no preconditions.
        let code = unsafe { windows_sys::Win32::Foundation::GetLastError() };
        tracing::warn!(
            code,
            "display awake: PowerCreateRequest failed, the host's screen timeout rules"
        );
        return None;
    }
    // SAFETY: the request we just made.
    if unsafe { PowerSetRequest(handle, PowerRequestDisplayRequired) } == 0 {
        // SAFETY: as above.
        let code = unsafe { windows_sys::Win32::Foundation::GetLastError() };
        // SAFETY: not handed out.
        unsafe { windows_sys::Win32::Foundation::CloseHandle(handle) };
        tracing::warn!(
            code,
            "display awake: PowerSetRequest failed, the host's screen timeout rules"
        );
        return None;
    }
    *session = Some((handle as usize, 1));
    tracing::info!("display awake: the host's screen is kept on for the session");
    Some(Guard {
        handle: Some(handle as usize),
    })
}

#[cfg(test)]
mod tests {
    use super::{acquire, SESSION};

    // One test for the whole lifecycle: the session's request is process
    // global, and the test harness runs functions in parallel.
    #[test]
    fn nested_acquires_share_the_request_and_the_last_drop_clears_it() {
        // No request can be made under Wine or on a failed creation: nothing
        // to share, and a later acquire retries the creation.
        let Some(first) = acquire() else {
            assert!(
                acquire().is_none(),
                "a failed creation stays without a request"
            );
            return;
        };
        // A nested acquire joins the held request: a live guard of its own,
        // not a second creation.
        let second = acquire().expect("a nested acquire shares the held request");
        assert_eq!(
            SESSION.lock().unwrap().as_ref().map(|entry| entry.1),
            Some(2),
            "two guards share the one request"
        );
        // Dropping the first guard while the second is alive keeps the
        // request: the count falls to one and the handle is still stored, so
        // no clear runs.
        drop(first);
        assert_eq!(
            SESSION.lock().unwrap().as_ref().map(|entry| entry.1),
            Some(1),
            "the surviving guard keeps the request active"
        );
        // The out-of-order second drop brings the count to zero: it clears.
        drop(second);
        assert!(
            SESSION.lock().unwrap().is_none(),
            "the last guard's drop cleared the request"
        );
    }
}
