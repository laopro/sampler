//! Pinch (pellizco) del touchpad en Wayland: winit no lo expone, así que
//! escuchamos zwp_pointer_gestures_v1 en una cola propia sobre la misma conexión.
use std::sync::mpsc;

use eframe::egui;

#[cfg(target_os = "linux")]
mod imp {
    use super::*;
    use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
    use wayland_client::protocol::{wl_pointer, wl_registry, wl_seat};
    use wayland_client::{Connection, Dispatch, QueueHandle, WEnum};
    use wayland_protocols::wp::pointer_gestures::zv1::client::{zwp_pointer_gesture_pinch_v1 as pinch, zwp_pointer_gestures_v1 as gest};

    struct St {
        tx: mpsc::Sender<f32>,
        ctx: egui::Context,
        seat: Option<wl_seat::WlSeat>,
        gestures: Option<gest::ZwpPointerGesturesV1>,
        pointer: Option<wl_pointer::WlPointer>,
        pinch: Option<pinch::ZwpPointerGesturePinchV1>,
        last: f64,
    }

    impl Dispatch<wl_registry::WlRegistry, ()> for St {
        fn event(s: &mut Self, r: &wl_registry::WlRegistry, e: wl_registry::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
            if let wl_registry::Event::Global { name, interface, version } = e {
                match interface.as_str() {
                    "wl_seat" if s.seat.is_none() => s.seat = Some(r.bind(name, version.min(5), qh, ())),
                    "zwp_pointer_gestures_v1" => s.gestures = Some(r.bind(name, version.min(1), qh, ())),
                    _ => {}
                }
            }
        }
    }
    impl Dispatch<wl_seat::WlSeat, ()> for St {
        fn event(s: &mut Self, seat: &wl_seat::WlSeat, e: wl_seat::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
            if let wl_seat::Event::Capabilities { capabilities: WEnum::Value(c) } = e {
                if c.contains(wl_seat::Capability::Pointer) && s.pointer.is_none() {
                    s.pointer = Some(seat.get_pointer(qh, ()));
                }
            }
        }
    }
    impl Dispatch<wl_pointer::WlPointer, ()> for St {
        fn event(_: &mut Self, _: &wl_pointer::WlPointer, _: wl_pointer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
    }
    impl Dispatch<gest::ZwpPointerGesturesV1, ()> for St {
        fn event(_: &mut Self, _: &gest::ZwpPointerGesturesV1, _: gest::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
    }
    impl Dispatch<pinch::ZwpPointerGesturePinchV1, ()> for St {
        fn event(s: &mut Self, _: &pinch::ZwpPointerGesturePinchV1, e: pinch::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
            match e {
                pinch::Event::Begin { .. } => s.last = 1.0,
                pinch::Event::Update { scale, .. } if scale > 0.0 => {
                    let f = (scale / s.last) as f32;
                    s.last = scale;
                    let _ = s.tx.send(f);
                    s.ctx.request_repaint();
                }
                _ => {}
            }
        }
    }

    pub fn start(cc: &eframe::CreationContext<'_>) -> Option<mpsc::Receiver<f32>> {
        let RawDisplayHandle::Wayland(h) = cc.display_handle().ok()?.as_raw() else { return None };
        let backend = unsafe { wayland_backend::client::Backend::from_foreign_display(h.display.as_ptr().cast()) };
        let conn = Connection::from_backend(backend);
        let (tx, rx) = mpsc::channel();
        let ctx = cc.egui_ctx.clone();
        std::thread::Builder::new()
            .name("gestos".into())
            .spawn(move || {
                let mut q = conn.new_event_queue();
                let qh = q.handle();
                conn.display().get_registry(&qh, ());
                let mut s = St { tx, ctx, seat: None, gestures: None, pointer: None, pinch: None, last: 1.0 };
                for _ in 0..3 {
                    if q.roundtrip(&mut s).is_err() {
                        return;
                    }
                }
                match (&s.gestures, &s.pointer) {
                    (Some(g), Some(p)) => s.pinch = Some(g.get_pinch_gesture(p, &qh, ())),
                    _ => return,
                }
                while q.blocking_dispatch(&mut s).is_ok() {}
            })
            .ok()?;
        Some(rx)
    }
}

#[cfg(target_os = "linux")]
pub use imp::start;

#[cfg(not(target_os = "linux"))]
pub fn start(_: &eframe::CreationContext<'_>) -> Option<mpsc::Receiver<f32>> {
    None
}
