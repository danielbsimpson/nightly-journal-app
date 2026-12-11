//! Thin cross-platform OS sleep/suspend notification adapter (ADR-0005, ADR-0007).
//!
//! Isolates OS power-event hooks behind [`SleepObserver`] so tests can deterministically
//! trigger sleep-lock behavior without suspending the host machine.
//!
//! - **Windows**: registers via `PowerRegisterSuspendResumeNotification` (`PBT_APMSUSPEND`).
//! - **macOS**: registers via IOKit (`IORegisterForSystemPower`, `kIOMessageSystemWillSleep`)
//!   on a dedicated `CFRunLoop` thread and acknowledges `IOAllowPowerChange` immediately.
//! - **Other platforms**: safe no-op fallback (the wall-clock jump detector in `router.rs`
//!   still provides defense-in-depth).

use std::io;
use std::sync::Arc;

use tracing::info;

use crate::router::AppState;

/// Callback invoked immediately when the OS signals system sleep/suspend.
pub type SleepCallback = Arc<dyn Fn() + Send + Sync>;

/// RAII handle for an active OS sleep/suspend subscription.
/// Dropping the subscription unregisters the OS callback cleanly.
pub struct SleepSubscription {
    cleanup: Option<Box<dyn FnOnce() + Send>>,
}

impl std::fmt::Debug for SleepSubscription {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SleepSubscription")
            .field("active", &self.cleanup.is_some())
            .finish()
    }
}

impl SleepSubscription {
    /// Construct a no-op subscription.
    pub fn noop() -> Self {
        Self { cleanup: None }
    }

    /// Construct a subscription that runs `cleanup` when dropped.
    pub fn from_cleanup(cleanup: impl FnOnce() + Send + 'static) -> Self {
        Self {
            cleanup: Some(Box::new(cleanup)),
        }
    }
}

impl Drop for SleepSubscription {
    fn drop(&mut self) {
        if let Some(cleanup) = self.cleanup.take() {
            cleanup();
        }
    }
}

/// Platform seam for observing OS sleep/suspend notifications.
pub trait SleepObserver: Send + Sync {
    fn subscribe(&self, on_sleep: SleepCallback) -> io::Result<SleepSubscription>;
}

/// Wire OS sleep/suspend events to immediately lock an encrypted journal,
/// zeroizing the RAM key and wiping the in-memory search index (ADR-0005).
pub fn wire_sleep_lock(
    observer: &dyn SleepObserver,
    state: Arc<AppState>,
) -> io::Result<SleepSubscription> {
    observer.subscribe(Arc::new(move || {
        if state.lock_journal() {
            info!("OS sleep/suspend event received; locked journal and wiped in-memory index.");
        }
    }))
}

/// Production OS sleep/suspend observer (Windows & macOS).
#[derive(Debug, Default, Clone, Copy)]
pub struct OsSleepObserver;

impl OsSleepObserver {
    pub fn new() -> Self {
        Self
    }
}

impl SleepObserver for OsSleepObserver {
    fn subscribe(&self, on_sleep: SleepCallback) -> io::Result<SleepSubscription> {
        subscribe_os_sleep(on_sleep)
    }
}

#[cfg(target_os = "windows")]
fn subscribe_os_sleep(on_sleep: SleepCallback) -> io::Result<SleepSubscription> {
    use std::ffi::c_void;

    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Power::{
        DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS, HPOWERNOTIFY, PowerRegisterSuspendResumeNotification,
        PowerUnregisterSuspendResumeNotification,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DEVICE_NOTIFY_CALLBACK, PBT_APMSUSPEND,
    };

    unsafe extern "system" fn power_callback(
        context: *const c_void,
        r#type: u32,
        _setting: *const c_void,
    ) -> u32 {
        if r#type == PBT_APMSUSPEND && !context.is_null() {
            let _ = std::panic::catch_unwind(|| {
                let callback = unsafe { &*(context as *const SleepCallback) };
                callback();
            });
        }
        0
    }

    let ctx_ptr = Box::into_raw(Box::new(on_sleep));
    let mut params = DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
        Callback: Some(power_callback),
        Context: ctx_ptr as *mut c_void,
    };

    let mut handle: *mut c_void = std::ptr::null_mut();
    let status = unsafe {
        PowerRegisterSuspendResumeNotification(
            DEVICE_NOTIFY_CALLBACK,
            &mut params as *mut DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS as *mut c_void,
            &mut handle,
        )
    };

    if status != ERROR_SUCCESS {
        unsafe {
            drop(Box::from_raw(ctx_ptr));
        }
        return Err(io::Error::from_raw_os_error(status as i32));
    }

    let handle_addr = handle as usize;
    let ctx_addr = ctx_ptr as usize;
    Ok(SleepSubscription::from_cleanup(move || unsafe {
        let _ = PowerUnregisterSuspendResumeNotification(handle_addr as HPOWERNOTIFY);
        drop(Box::from_raw(ctx_addr as *mut SleepCallback));
    }))
}

#[cfg(target_os = "macos")]
fn subscribe_os_sleep(on_sleep: SleepCallback) -> io::Result<SleepSubscription> {
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;

    const K_IO_MESSAGE_CAN_SYSTEM_SLEEP: u32 = 0xE000_0270;
    const K_IO_MESSAGE_SYSTEM_WILL_SLEEP: u32 = 0xE000_0280;

    type IoConnect = u32;
    type IoObject = u32;
    type IoNotificationPortRef = *mut c_void;
    type CfRunLoopRef = *mut c_void;
    type CfRunLoopSourceRef = *mut c_void;
    type CfStringRef = *const c_void;

    type IoServiceInterestCallback = unsafe extern "C" fn(
        refcon: *mut c_void,
        service: IoObject,
        message_type: u32,
        message_argument: *mut c_void,
    );

    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        fn IORegisterForSystemPower(
            refcon: *mut c_void,
            the_port_ref: *mut IoNotificationPortRef,
            callback: IoServiceInterestCallback,
            notifier: *mut IoObject,
        ) -> IoConnect;
        fn IONotificationPortGetRunLoopSource(notify: IoNotificationPortRef) -> CfRunLoopSourceRef;
        fn IONotificationPortDestroy(notify: IoNotificationPortRef);
        fn IODeregisterForSystemPower(notifier: *mut IoObject) -> i32;
        fn IOServiceClose(connect: IoConnect) -> i32;
        fn IOAllowPowerChange(kernel_port: IoConnect, notification_id: isize) -> i32;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFRunLoopDefaultMode: CfStringRef;
        fn CFRunLoopGetCurrent() -> CfRunLoopRef;
        fn CFRunLoopAddSource(rl: CfRunLoopRef, source: CfRunLoopSourceRef, mode: CfStringRef);
        fn CFRunLoopRunInMode(
            mode: CfStringRef,
            seconds: f64,
            return_after_source_handled: u8,
        ) -> i32;
        fn CFRunLoopStop(rl: CfRunLoopRef);
    }

    struct MacSleepContext {
        root_port: IoConnect,
        on_sleep: SleepCallback,
    }

    unsafe extern "C" fn power_callback(
        refcon: *mut c_void,
        _service: IoObject,
        message_type: u32,
        message_argument: *mut c_void,
    ) {
        if refcon.is_null() {
            return;
        }
        let ctx = unsafe { &*(refcon as *const MacSleepContext) };
        match message_type {
            K_IO_MESSAGE_CAN_SYSTEM_SLEEP => unsafe {
                IOAllowPowerChange(ctx.root_port, message_argument as isize);
            },
            K_IO_MESSAGE_SYSTEM_WILL_SLEEP => {
                let _ = std::panic::catch_unwind(|| {
                    (ctx.on_sleep)();
                });
                unsafe {
                    IOAllowPowerChange(ctx.root_port, message_argument as isize);
                }
            }
            _ => {}
        }
    }

    let stop_requested = Arc::new(AtomicBool::new(false));
    let thread_stop = Arc::clone(&stop_requested);
    let (ready_tx, ready_rx) = mpsc::channel::<io::Result<usize>>();
    let join_handle = std::thread::Builder::new()
        .name("macos-sleep-observer".to_string())
        .spawn(move || {
            let ctx_ptr = Box::into_raw(Box::new(MacSleepContext {
                root_port: 0,
                on_sleep,
            }));
            let mut notify_port: IoNotificationPortRef = std::ptr::null_mut();
            let mut notifier: IoObject = 0;

            let root_port = unsafe {
                IORegisterForSystemPower(
                    ctx_ptr as *mut c_void,
                    &mut notify_port,
                    power_callback,
                    &mut notifier,
                )
            };

            if root_port == 0 || notify_port.is_null() {
                unsafe {
                    drop(Box::from_raw(ctx_ptr));
                }
                let _ = ready_tx.send(Err(io::Error::other(
                    "IORegisterForSystemPower failed",
                )));
                return;
            }

            unsafe {
                (*ctx_ptr).root_port = root_port;
                let run_loop = CFRunLoopGetCurrent();
                let source = IONotificationPortGetRunLoopSource(notify_port);
                CFRunLoopAddSource(run_loop, source, kCFRunLoopDefaultMode);
                let _ = ready_tx.send(Ok(run_loop as usize));
                while !thread_stop.load(Ordering::Acquire) {
                    CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.25, 0);
                }

                IODeregisterForSystemPower(&mut notifier);
                IOServiceClose(root_port);
                IONotificationPortDestroy(notify_port);
                drop(Box::from_raw(ctx_ptr));
            }
        })?;

    let run_loop_addr = ready_rx
        .recv()
        .map_err(|_| io::Error::other("macOS sleep observer thread exited unexpectedly"))??;

    Ok(SleepSubscription::from_cleanup(move || {
        stop_requested.store(true, Ordering::Release);
        unsafe {
            CFRunLoopStop(run_loop_addr as CfRunLoopRef);
        }
        let _ = join_handle.join();
    }))
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn subscribe_os_sleep(_on_sleep: SleepCallback) -> io::Result<SleepSubscription> {
    Ok(SleepSubscription::noop())
}
