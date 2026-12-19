use std::cell::RefCell;
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{HtmlElement, PointerEvent, Window};

/// Фиксированный шаг симуляции затухающей пружины: 4 мс (250 шагов/с).
const FIXED_STEP_MS: f64 = 4.0;
/// Потолок догона после сна окна (оптимизация 2).
const MAX_DT_MS: f64 = 100.0;
/// Порог остановки `requestAnimationFrame` в покое (оптимизация 1).
const REST_EPSILON: f64 = 0.001;

/// Одна ось затухающей пружины по формуле `millkivey/apple-buttons`.
#[derive(Debug, Clone, Copy)]
struct Axis {
    at: f64,
    to: f64,
    speed: f64,
}

impl Axis {
    const fn new() -> Self {
        Self {
            at: 0.0,
            to: 0.0,
            speed: 0.0,
        }
    }

    fn step(&mut self) {
        self.speed += (self.to - self.at) * 0.005 - self.speed * 0.06;
        self.at += self.speed;
    }

    fn is_resting(&self) -> bool {
        (self.to - self.at).abs() < REST_EPSILON && self.speed.abs() < REST_EPSILON
    }

    fn snap(&mut self) {
        self.at = self.to;
        self.speed = 0.0;
    }
}

struct SpringState {
    el: HtmlElement,
    press: Axis,
    x: Axis,
    y: Axis,
    dragging: bool,
    from_x: f64,
    from_y: f64,
    /// Кэш ширины кнопки на момент `pointerdown` (оптимизация 3).
    cached_width: f64,
    last_ts: Option<f64>,
    acc_ms: f64,
    raf_id: Option<i32>,
    raf_cb: Option<Closure<dyn FnMut(f64)>>,
}

impl SpringState {
    fn new(el: HtmlElement) -> Self {
        let initial_w = el.offset_width().max(1) as f64;
        Self {
            el,
            press: Axis::new(),
            x: Axis::new(),
            y: Axis::new(),
            dragging: false,
            from_x: 0.0,
            from_y: 0.0,
            cached_width: initial_w,
            last_ts: None,
            acc_ms: 0.0,
            raf_id: None,
            raf_cb: None,
        }
    }

    fn apply_styles(&self) {
        let width = self.cached_width.max(1.0);
        let grow = 1.0 + self.press.at * 20.0 / width;
        let far = self.x.at.abs() - self.y.at.abs();
        let long = 1.0 + far * 1.2 / width;
        let light = (self.press.at * 0.25).clamp(0.0, 0.35);

        let style = self.el.style();
        let _ = style.set_property("translate", &format!("{:.3}px {:.3}px", self.x.at, self.y.at));
        let _ = style.set_property("scale", &format!("{:.5} {:.5}", grow * long, grow / long));
        let _ = style.set_property("--light", &format!("{:.4}", light));
    }

    fn update_pointer_highlight(&self, client_x: f64, client_y: f64) {
        let rect = self.el.get_bounding_client_rect();
        let lx = client_x - rect.left();
        let ly = client_y - rect.top();
        let style = self.el.style();
        let _ = style.set_property("--x", &format!("{:.1}px", lx));
        let _ = style.set_property("--y", &format!("{:.1}px", ly));
    }
}

fn ensure_raf(state: &Rc<RefCell<SpringState>>, window: &Window) {
    let already_running = state.borrow().raf_id.is_some();
    if already_running {
        return;
    }

    let weak_state = Rc::downgrade(state);
    let win_clone = window.clone();

    let cb = Closure::new(move |ts: f64| {
        let Some(rc) = weak_state.upgrade() else {
            return;
        };

        let should_continue = {
            let mut st = rc.borrow_mut();
            st.raf_id = None;

            let raw_dt = match st.last_ts {
                Some(prev) => (ts - prev).max(0.0),
                None => FIXED_STEP_MS,
            };
            st.last_ts = Some(ts);

            let clamped_dt = raw_dt.min(MAX_DT_MS);
            st.acc_ms += clamped_dt;

            while st.acc_ms >= FIXED_STEP_MS {
                st.press.step();
                st.x.step();
                st.y.step();
                st.acc_ms -= FIXED_STEP_MS;
            }

            let resting = !st.dragging
                && st.press.is_resting()
                && st.x.is_resting()
                && st.y.is_resting();

            if resting {
                st.press.snap();
                st.x.snap();
                st.y.snap();
                st.last_ts = None;
                st.acc_ms = 0.0;
                st.apply_styles();
                false
            } else {
                st.apply_styles();
                true
            }
        };

        if should_continue {
            let next_id = {
                let st = rc.borrow();
                st.raf_cb
                    .as_ref()
                    .and_then(|c| win_clone.request_animation_frame(c.as_ref().unchecked_ref()).ok())
            };
            if let Some(id) = next_id {
                rc.borrow_mut().raf_id = Some(id);
            }
        } else {
            rc.borrow_mut().raf_cb = None;
        }
    });

    let id = window
        .request_animation_frame(cb.as_ref().unchecked_ref())
        .ok();
    let mut st = state.borrow_mut();
    st.raf_cb = Some(cb);
    st.raf_id = id;
}

/// Подключает пружинную физику `apple-buttons` к элементу `.apple-btn`.
pub fn attach_spring_button(window: &Window, el: HtmlElement) {
    let state = Rc::new(RefCell::new(SpringState::new(el.clone())));

    // pointerdown
    {
        let st_rc = state.clone();
        let win = window.clone();
        let target_el = el.clone();
        let closure = Closure::<dyn FnMut(PointerEvent)>::new(move |ev: PointerEvent| {
            let _ = target_el.set_pointer_capture(ev.pointer_id());
            {
                let mut st = st_rc.borrow_mut();
                st.dragging = true;
                st.cached_width = st.el.offset_width().max(1) as f64;
                st.from_x = ev.client_x() as f64;
                st.from_y = ev.client_y() as f64;
                st.press.to = 1.0;
                st.x.to = 0.0;
                st.y.to = 0.0;
                st.update_pointer_highlight(st.from_x, st.from_y);
            }
            ensure_raf(&st_rc, &win);
        });
        let _ = el.add_event_listener_with_callback("pointerdown", closure.as_ref().unchecked_ref());
        closure.forget();
    }

    // pointermove
    {
        let st_rc = state.clone();
        let win = window.clone();
        let closure = Closure::<dyn FnMut(PointerEvent)>::new(move |ev: PointerEvent| {
            let active = {
                let mut st = st_rc.borrow_mut();
                if !st.dragging {
                    false
                } else {
                    let cx = ev.client_x() as f64;
                    let cy = ev.client_y() as f64;
                    st.x.to = 8.0 * ((cx - st.from_x) / 90.0).tanh();
                    st.y.to = 8.0 * ((cy - st.from_y) / 90.0).tanh();
                    st.update_pointer_highlight(cx, cy);
                    true
                }
            };
            if active {
                ensure_raf(&st_rc, &win);
            }
        });
        let _ = el.add_event_listener_with_callback("pointermove", closure.as_ref().unchecked_ref());
        closure.forget();
    }

    // pointerup / pointercancel
    let bind_release = |event_name: &str, st_rc: Rc<RefCell<SpringState>>, win: Window, target: HtmlElement| {
        let closure = Closure::<dyn FnMut(PointerEvent)>::new(move |ev: PointerEvent| {
            let _ = target.release_pointer_capture(ev.pointer_id());
            {
                let mut st = st_rc.borrow_mut();
                st.dragging = false;
                st.press.to = 0.0;
                st.x.to = 0.0;
                st.y.to = 0.0;
            }
            ensure_raf(&st_rc, &win);
        });
        let _ = el.add_event_listener_with_callback(event_name, closure.as_ref().unchecked_ref());
        closure.forget();
    };

    bind_release("pointerup", state.clone(), window.clone(), el.clone());
    bind_release("pointercancel", state, window.clone(), el.clone());
}
