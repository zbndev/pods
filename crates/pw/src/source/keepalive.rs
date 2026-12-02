//! A streaming silence node on the source's existing core and loop.

use std::ffi::{CStr, CString, c_void};
use std::io;
use std::ptr::{self, NonNull};

use super::{Core, Locked, NO_TARGET, OpenError, Pod, STRIDE, Source, frames};
use crate::{ffi, pod};

const NAME: &CStr = c"pods_a2dp_keepalive";
const RATE_HZ: u32 = 48_000;
const PROPERTIES: usize = 7;

#[derive(Debug)]
pub(super) struct Keepalive {
    raw: NonNull<ffi::pw_stream>,
    thread_loop: NonNull<ffi::pw_thread_loop>,
    hook: NonNull<ffi::spa_hook>,
    target_serial: u32,
}

impl Source {
    /// Holds the named sink serial awake with silent PCM, or withdraws the playback stream.
    pub fn set_keepalive(&mut self, target_serial: Option<u32>) -> Result<(), OpenError> {
        if self.keepalive.as_ref().map(|stream| stream.target_serial) == target_serial {
            return Ok(());
        }
        self.keepalive = None;
        if let Some(serial) = target_serial {
            self.keepalive = Some(Keepalive::connect(&self.core, serial)?);
        }
        Ok(())
    }
}

impl Keepalive {
    #[expect(
        unsafe_code,
        reason = "connects a playback stream under its loop's lock"
    )]
    fn connect(core: &Core, target_serial: u32) -> Result<Self, OpenError> {
        let serial =
            CString::new(target_serial.to_string()).map_err(|error| OpenError::Library {
                call: "target.object",
                error: io::Error::new(io::ErrorKind::InvalidInput, error),
            })?;
        let items: [_; PROPERTIES] = [
            (c"node.name", NAME),
            (c"node.description", c"Pods A2DP Keepalive"),
            (c"application.name", c"pods"),
            (c"media.type", c"Audio"),
            (c"media.category", c"Playback"),
            (c"target.object", serial.as_c_str()),
            (c"node.dont-fallback", c"true"),
        ]
        .map(|(key, value)| ffi::spa_dict_item {
            key: key.as_ptr(),
            value: value.as_ptr(),
        });
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            reason = "the property count is seven"
        )]
        let n_items = PROPERTIES as u32;
        let dict = ffi::spa_dict {
            flags: 0,
            n_items,
            items: items.as_ptr(),
        };
        let format = Pod::new(&pod::format(RATE_HZ));
        let mut params = [format.as_ptr()];
        let _lock = Locked::take(core.thread_loop);
        // SAFETY: the dictionary and its strings are live while the library copies them.
        let properties = unsafe { ffi::pw_properties_new_dict(&raw const dict) };
        if properties.is_null() {
            return Err(OpenError::null("pw_properties_new_dict"));
        }
        // SAFETY: the core is live under the lock, and the stream takes ownership of the properties.
        let raw = unsafe { ffi::pw_stream_new(core.raw.as_ptr(), NAME.as_ptr(), properties) };
        let raw = NonNull::new(raw).ok_or_else(|| OpenError::null("pw_stream_new"))?;
        let hook = NonNull::from(Box::leak(Box::new(ffi::spa_hook {
            link: ffi::spa_list {
                next: ptr::null_mut(),
                prev: ptr::null_mut(),
            },
            cb: ffi::spa_callbacks {
                funcs: ptr::null(),
                data: ptr::null_mut(),
            },
            removed: None,
            priv_: ptr::null_mut(),
        })));
        // SAFETY: the loop is locked, and the hook, stream pointer and events outlive the listener.
        unsafe {
            ffi::pw_stream_add_listener(
                raw.as_ptr(),
                hook.as_ptr(),
                &raw const EVENTS,
                raw.as_ptr().cast(),
            );
        }
        let playback = Self {
            raw,
            thread_loop: core.thread_loop,
            hook,
            target_serial,
        };
        let flags = ffi::PW_STREAM_FLAG_AUTOCONNECT
            | ffi::PW_STREAM_FLAG_DONT_RECONNECT
            | ffi::PW_STREAM_FLAG_MAP_BUFFERS
            | ffi::PW_STREAM_FLAG_RT_PROCESS;
        // SAFETY: the stream is live under the lock and the library copies the one aligned format pod.
        let connected = unsafe {
            ffi::pw_stream_connect(
                raw.as_ptr(),
                ffi::SPA_DIRECTION_OUTPUT,
                NO_TARGET,
                flags,
                params.as_mut_ptr(),
                1,
            )
        };
        if connected < 0 {
            return Err(OpenError::negative("pw_stream_connect", connected));
        }
        Ok(playback)
    }
}

impl Drop for Keepalive {
    #[expect(
        unsafe_code,
        reason = "disconnects and destroys the playback stream under its loop's lock"
    )]
    fn drop(&mut self) {
        let _lock = Locked::take(self.thread_loop);
        // SAFETY: the stream and its core are live and the loop is locked.
        unsafe { ffi::pw_stream_disconnect(self.raw.as_ptr()) };
        // SAFETY: the lock is held and this removes the listener before the hook is dropped.
        unsafe { ffi::pw_stream_destroy(self.raw.as_ptr()) };
        // SAFETY: connect leaked this box, and the library no longer holds its pointer.
        drop(unsafe { Box::from_raw(self.hook.as_ptr()) });
    }
}

// A playback error stays on this stream and never reaches the microphone's watch.
static EVENTS: ffi::pw_stream_events = ffi::pw_stream_events {
    version: 0,
    destroy: None,
    state_changed: None,
    control_info: None,
    io_changed: None,
    param_changed: None,
    add_buffer: None,
    remove_buffer: None,
    process: Some(on_process),
    drained: None,
    command: None,
    trigger_done: None,
};

#[expect(
    unsafe_code,
    reason = "fills a mapped buffer on the playback stream's data thread"
)]
extern "C" fn on_process(data: *mut c_void) {
    let stream = data.cast::<ffi::pw_stream>();
    // SAFETY: the listener holds this stream pointer while its data thread runs the callback.
    let buffer = unsafe { ffi::pw_stream_dequeue_buffer(stream) };
    // SAFETY: the buffer is null or belongs to this callback until it is queued.
    let Some(buffer) = (unsafe { buffer.as_mut() }) else {
        return;
    };
    // SAFETY: the stream mapped the dequeued buffer and frames checks the data block.
    if let Some(frames) = unsafe { frames(buffer) } {
        frames.samples.fill(0.0);
        *frames.chunk = ffi::spa_chunk {
            offset: 0,
            size: frames.count.saturating_mul(STRIDE),
            stride: STRIDE.cast_signed(),
            flags: 0,
        };
        buffer.size = u64::from(frames.count);
    }
    // SAFETY: the buffer came from this stream, including an unusable buffer left untouched.
    unsafe { ffi::pw_stream_queue_buffer(stream, buffer) };
}
