use std::sync::{Arc, Mutex};

#[cfg(target_os = "linux")]
use std::os::unix::net::UnixStream;
#[cfg(target_os = "linux")]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(target_os = "linux")]
use std::thread::JoinHandle;

/// Accumulated incremental trackpad pinch-zoom and two-finger pan delta from Wayland pointer gestures.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PinchDelta {
    pub zoom_factor: f32,
    pub pan_delta: [f32; 2],
}

impl Default for PinchDelta {
    fn default() -> Self {
        Self {
            zoom_factor: 1.0,
            pan_delta: [0.0, 0.0],
        }
    }
}

/// Converts a Wayland `zwp_pointer_gesture_pinch_v1::update` event (cumulative `scale`,
/// incremental center `dx`/`dy`) into an incremental zoom multiplier and pan delta.
pub fn accumulate_pinch_update(
    last_scale: &mut f32,
    scale: f64,
    dx: f64,
    dy: f64,
    acc: &mut PinchDelta,
) {
    if scale.is_finite() && scale > 0.01 && last_scale.is_finite() && *last_scale > 0.01 {
        let s = scale as f32;
        let factor = (s / *last_scale).clamp(0.5, 2.0);
        *last_scale = s;
        acc.zoom_factor = (acc.zoom_factor * factor).clamp(0.25, 4.0);
    }
    if dx.is_finite() {
        acc.pan_delta[0] += dx as f32;
    }
    if dy.is_finite() {
        acc.pan_delta[1] += dy as f32;
    }
}

/// Background listener for native Wayland `zwp_pointer_gestures_v1` pinch-to-zoom events.
pub struct WaylandGestureListener {
    shared: Arc<Mutex<PinchDelta>>,
    #[cfg(target_os = "linux")]
    shutdown: Arc<AtomicBool>,
    #[cfg(target_os = "linux")]
    shutdown_tx: Option<UnixStream>,
    #[cfg(target_os = "linux")]
    thread: Option<JoinHandle<()>>,
}

impl WaylandGestureListener {
    /// Atomically drains and resets any accumulated pinch-zoom / pan deltas since the last frame.
    pub fn take_delta(&self) -> PinchDelta {
        let Ok(mut guard) = self.shared.lock() else {
            return PinchDelta::default();
        };
        std::mem::take(&mut *guard)
    }

    /// Creates a mock listener paired with its shared delta accumulator for headless tests.
    pub fn new_mock() -> (Self, Arc<Mutex<PinchDelta>>) {
        let shared = Arc::new(Mutex::new(PinchDelta::default()));
        let listener = Self {
            shared: Arc::clone(&shared),
            #[cfg(target_os = "linux")]
            shutdown: Arc::new(AtomicBool::new(false)),
            #[cfg(target_os = "linux")]
            shutdown_tx: None,
            #[cfg(target_os = "linux")]
            thread: None,
        };
        (listener, shared)
    }

    #[cfg(target_os = "linux")]
    pub fn start_from_handles(
        display: raw_window_handle::RawDisplayHandle,
        window: raw_window_handle::RawWindowHandle,
        on_event: Arc<dyn Fn() + Send + Sync>,
    ) -> Option<Self> {
        let raw_window_handle::RawDisplayHandle::Wayland(wl_disp) = display else {
            return None;
        };
        let raw_window_handle::RawWindowHandle::Wayland(wl_win) = window else {
            return None;
        };
        let display_ptr = wl_disp.display.as_ptr() as usize;
        let target_surface = wl_win.surface.as_ptr() as usize;
        if display_ptr == 0 {
            return None;
        }

        let (shutdown_rx, shutdown_tx) = UnixStream::pair().ok()?;
        let _ = shutdown_rx.set_nonblocking(true);

        let shared = Arc::new(Mutex::new(PinchDelta::default()));
        let shared_thread = Arc::clone(&shared);
        let shutdown = Arc::new(AtomicBool::new(false));
        let shutdown_thread = Arc::clone(&shutdown);

        let thread = std::thread::Builder::new()
            .name("omadraw-wl-gestures".into())
            .spawn(move || {
                linux_wayland::run_listener(
                    display_ptr,
                    target_surface,
                    shared_thread,
                    shutdown_thread,
                    shutdown_rx,
                    on_event,
                );
            })
            .ok()?;

        Some(Self {
            shared,
            shutdown,
            shutdown_tx: Some(shutdown_tx),
            thread: Some(thread),
        })
    }
}

#[cfg(target_os = "linux")]
impl Drop for WaylandGestureListener {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        self.shutdown_tx.take();
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(target_os = "linux")]
mod linux_wayland {
    use std::os::fd::AsRawFd;
    use std::os::unix::net::UnixStream;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    use wayland_client::protocol::wl_pointer::{self, WlPointer};
    use wayland_client::protocol::wl_registry::{self, WlRegistry};
    use wayland_client::protocol::wl_seat::{self, Capability, WlSeat};
    use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum};
    use wayland_protocols::wp::pointer_gestures::zv1::client::zwp_pointer_gesture_pinch_v1::{
        self, ZwpPointerGesturePinchV1,
    };
    use wayland_protocols::wp::pointer_gestures::zv1::client::zwp_pointer_gestures_v1::{
        self, ZwpPointerGesturesV1,
    };

    use super::{accumulate_pinch_update, PinchDelta};

    const POLLIN: i16 = 0x001;
    const POLLERR: i16 = 0x008;
    const POLLHUP: i16 = 0x010;

    #[repr(C)]
    struct PollFd {
        fd: i32,
        events: i16,
        revents: i16,
    }

    extern "C" {
        fn poll(fds: *mut PollFd, nfds: usize, timeout: i32) -> i32;
    }

    struct GestureState {
        target_surface: usize,
        shared: Arc<Mutex<PinchDelta>>,
        on_event: Arc<dyn Fn() + Send + Sync>,
        seat: Option<WlSeat>,
        pointer: Option<WlPointer>,
        gestures: Option<ZwpPointerGesturesV1>,
        pinch: Option<ZwpPointerGesturePinchV1>,
        pinch_active: bool,
        last_scale: f32,
    }

    impl GestureState {
        fn maybe_bind_pinch(&mut self, qh: &QueueHandle<Self>) {
            if self.pinch.is_none() {
                if let (Some(pointer), Some(gestures)) = (&self.pointer, &self.gestures) {
                    self.pinch = Some(gestures.get_pinch_gesture(pointer, qh, ()));
                }
            }
        }
    }

    impl Dispatch<WlRegistry, ()> for GestureState {
        fn event(
            state: &mut Self,
            registry: &WlRegistry,
            event: wl_registry::Event,
            _: &(),
            _: &Connection,
            qh: &QueueHandle<Self>,
        ) {
            if let wl_registry::Event::Global {
                name,
                interface,
                version,
            } = event
            {
                if interface == WlSeat::interface().name && state.seat.is_none() {
                    let seat = registry.bind::<WlSeat, _, _>(name, version.min(7), qh, ());
                    state.seat = Some(seat);
                } else if interface == ZwpPointerGesturesV1::interface().name
                    && state.gestures.is_none()
                {
                    let gestures =
                        registry.bind::<ZwpPointerGesturesV1, _, _>(name, version.min(3), qh, ());
                    state.gestures = Some(gestures);
                    state.maybe_bind_pinch(qh);
                }
            }
        }
    }

    impl Dispatch<WlSeat, ()> for GestureState {
        fn event(
            state: &mut Self,
            seat: &WlSeat,
            event: wl_seat::Event,
            _: &(),
            _: &Connection,
            qh: &QueueHandle<Self>,
        ) {
            if let wl_seat::Event::Capabilities {
                capabilities: WEnum::Value(caps),
            } = event
            {
                if caps.contains(Capability::Pointer) && state.pointer.is_none() {
                    state.pointer = Some(seat.get_pointer(qh, ()));
                    state.maybe_bind_pinch(qh);
                }
            }
        }
    }

    impl Dispatch<WlPointer, ()> for GestureState {
        fn event(
            _: &mut Self,
            _: &WlPointer,
            _: wl_pointer::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<ZwpPointerGesturesV1, ()> for GestureState {
        fn event(
            _: &mut Self,
            _: &ZwpPointerGesturesV1,
            _: zwp_pointer_gestures_v1::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<ZwpPointerGesturePinchV1, ()> for GestureState {
        fn event(
            state: &mut Self,
            _: &ZwpPointerGesturePinchV1,
            event: zwp_pointer_gesture_pinch_v1::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            match event {
                zwp_pointer_gesture_pinch_v1::Event::Begin { surface, .. } => {
                    let surf_ptr = surface.id().as_ptr() as usize;
                    state.pinch_active =
                        state.target_surface == 0 || surf_ptr == state.target_surface;
                    state.last_scale = 1.0;
                }
                zwp_pointer_gesture_pinch_v1::Event::Update { dx, dy, scale, .. } => {
                    if !state.pinch_active {
                        return;
                    }
                    if let Ok(mut guard) = state.shared.lock() {
                        accumulate_pinch_update(&mut state.last_scale, scale, dx, dy, &mut guard);
                    }
                    (state.on_event)();
                }
                zwp_pointer_gesture_pinch_v1::Event::End { .. } => {
                    state.pinch_active = false;
                    state.last_scale = 1.0;
                }
                _ => {}
            }
        }
    }

    pub fn run_listener(
        display_ptr: usize,
        target_surface: usize,
        shared: Arc<Mutex<PinchDelta>>,
        shutdown: Arc<AtomicBool>,
        shutdown_rx: UnixStream,
        on_event: Arc<dyn Fn() + Send + Sync>,
    ) {
        // SAFETY: `display_ptr` comes from eframe's live Wayland `RawDisplayHandle`, and
        // `WaylandGestureListener` joins this thread in `Drop` while the window is alive.
        let backend = unsafe {
            wayland_backend::client::Backend::from_foreign_display(display_ptr as *mut _)
        };
        let conn = Connection::from_backend(backend);
        let mut event_queue = conn.new_event_queue::<GestureState>();
        let qh = event_queue.handle();
        let _registry = conn.display().get_registry(&qh, ());

        let mut state = GestureState {
            target_surface,
            shared,
            on_event,
            seat: None,
            pointer: None,
            gestures: None,
            pinch: None,
            pinch_active: false,
            last_scale: 1.0,
        };

        if event_queue.roundtrip(&mut state).is_err() {
            return;
        }
        if event_queue.roundtrip(&mut state).is_err() {
            return;
        }
        if state.pinch.is_none() {
            return;
        }

        let shutdown_fd = shutdown_rx.as_raw_fd();
        while !shutdown.load(Ordering::Acquire) {
            if event_queue.dispatch_pending(&mut state).is_err() {
                break;
            }
            let _ = event_queue.flush();

            if let Some(read_guard) = event_queue.prepare_read() {
                if shutdown.load(Ordering::Acquire) {
                    drop(read_guard);
                    break;
                }
                let wl_fd = read_guard.connection_fd().as_raw_fd();
                let mut fds = [
                    PollFd {
                        fd: wl_fd,
                        events: POLLIN,
                        revents: 0,
                    },
                    PollFd {
                        fd: shutdown_fd,
                        events: POLLIN,
                        revents: 0,
                    },
                ];
                // SAFETY: `fds` is a valid 2-element stack array of `PollFd`.
                let ret = unsafe { poll(fds.as_mut_ptr(), fds.len(), -1) };
                if ret < 0 {
                    let err = std::io::Error::last_os_error();
                    drop(read_guard);
                    if err.kind() == std::io::ErrorKind::Interrupted {
                        continue;
                    }
                    break;
                }
                if fds[1].revents != 0 || shutdown.load(Ordering::Acquire) {
                    drop(read_guard);
                    break;
                }
                if (fds[0].revents & POLLIN) != 0 {
                    match read_guard.read() {
                        Ok(_) => {}
                        Err(wayland_backend::client::WaylandError::Io(e))
                            if e.kind() == std::io::ErrorKind::WouldBlock => {}
                        Err(_) => break,
                    }
                } else if (fds[0].revents & (POLLERR | POLLHUP)) != 0 {
                    drop(read_guard);
                    break;
                } else {
                    drop(read_guard);
                }
            }

            if event_queue.dispatch_pending(&mut state).is_err() {
                break;
            }
        }

        if let Some(pinch) = state.pinch.take() {
            pinch.destroy();
        }
        if let Some(pointer) = state.pointer.take() {
            if pointer.version() >= 3 {
                pointer.release();
            }
        }
        if let Some(gestures) = state.gestures.take() {
            if gestures.version() >= 2 {
                gestures.release();
            }
        }
        if let Some(seat) = state.seat.take() {
            if seat.version() >= 5 {
                seat.release();
            }
        }
        let _ = event_queue.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accumulate_pinch_update_tracks_incremental_scale_and_pan() {
        let mut last_scale = 1.0_f32;
        let mut acc = PinchDelta::default();

        accumulate_pinch_update(&mut last_scale, 1.25, 4.0, -2.0, &mut acc);
        assert!((acc.zoom_factor - 1.25).abs() < 1e-4);
        assert!((last_scale - 1.25).abs() < 1e-4);
        assert_eq!(acc.pan_delta, [4.0, -2.0]);

        // Cumulative Wayland scale 1.50 after 1.25 -> incremental ratio 1.20
        accumulate_pinch_update(&mut last_scale, 1.50, 1.5, 3.0, &mut acc);
        assert!((acc.zoom_factor - 1.50).abs() < 1e-4);
        assert!((last_scale - 1.50).abs() < 1e-4);
        assert_eq!(acc.pan_delta, [5.5, 1.0]);

        // Pinching inward back to 0.75 -> incremental ratio 0.50 -> net 0.75
        accumulate_pinch_update(&mut last_scale, 0.75, 0.0, 0.0, &mut acc);
        assert!((acc.zoom_factor - 0.75).abs() < 1e-4);
        assert!((last_scale - 0.75).abs() < 1e-4);

        // Invalid scale values are ignored cleanly without corrupting state
        accumulate_pinch_update(&mut last_scale, 0.0, 2.0, -1.0, &mut acc);
        accumulate_pinch_update(&mut last_scale, f64::NAN, f64::NAN, 1.0, &mut acc);
        assert!((acc.zoom_factor - 0.75).abs() < 1e-4);
        assert_eq!(acc.pan_delta, [7.5, 1.0]);
    }
}
