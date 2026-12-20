//! Wayland dispatch runs on the same GLib context as the controller and D-Bus.
use crate::{
    hyprland::HyprMonitor,
    layer_shell::{Event, Window},
    scene::Imports,
};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, SurfaceData},
    delegate_compositor, delegate_keyboard, delegate_layer, delegate_output, delegate_pointer, delegate_registry, delegate_seat,
    delegate_shm, delegate_subcompositor, delegate_touch,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers, RepeatInfo},
        pointer::{CursorIcon, PointerData, PointerEvent, PointerEventKind, PointerHandler, ThemeSpec, ThemedPointer},
        touch::TouchHandler,
        Capability, SeatHandler, SeatState,
    },
    shell::{
        wlr_layer::{LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure},
        WaylandSurface,
    },
    shm::{slot::SlotPool, Shm, ShmHandler},
    subcompositor::SubcompositorState,
};
use std::{
    cell::{Cell, OnceCell, RefCell},
    os::fd::AsFd,
    rc::{Rc, Weak},
};
use wayland_client::{
    delegate_noop,
    globals::registry_queue_init,
    protocol::{
        wl_buffer::WlBuffer,
        wl_keyboard::WlKeyboard,
        wl_output::{Transform, WlOutput},
        wl_pointer::WlPointer,
        wl_seat::WlSeat,
        wl_surface::WlSurface,
        wl_touch::WlTouch,
    },
    Connection, Dispatch, Proxy, QueueHandle,
};
use wayland_protocols::wp::{
    fractional_scale::v1::client::{
        wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
        wp_fractional_scale_v1::{self, WpFractionalScaleV1},
    },
    linux_dmabuf::zv1::client::{
        zwp_linux_buffer_params_v1,
        zwp_linux_buffer_params_v1::ZwpLinuxBufferParamsV1,
        zwp_linux_dmabuf_v1::{self, ZwpLinuxDmabufV1},
    },
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};
type Q = QueueHandle<DispatchState>;
thread_local! {static CLIENT: OnceCell<Rc<Client>> = const { OnceCell::new() };}
pub fn started() -> bool {
    CLIENT.with(|c| c.get().is_some())
}
pub(crate) fn client() -> Rc<Client> {
    CLIENT.with(|c| c.get().unwrap().clone())
}

pub(crate) struct Client {
    pub conn: Connection,
    pub qh: Q,
    pub compositor: CompositorState,
    pub subs: SubcompositorState,
    pub shell: LayerShell,
    pub viewport: WpViewporter,
    pub fractional: Option<WpFractionalScaleManagerV1>,
    pub pool: RefCell<SlotPool>,
    pub shm_rgba: Cell<bool>,
    pub dma: Option<ZwpLinuxDmabufV1>,
    pub imports: RefCell<Imports>,
    pub modifiers: RefCell<Vec<u64>>,
    pub windows: RefCell<Vec<Weak<Window>>>,
    pub outputs: RefCell<Vec<(WlOutput, HyprMonitor, i64)>>,
    pointer: RefCell<Option<ThemedPointer<PointerData>>>,
}
impl Client {
    pub fn flush(&self) {
        let _ = self.conn.flush();
    }
    pub fn cursor(&self, grabbing: bool) {
        if let Some(p) = self.pointer.borrow().as_ref() {
            let _ = p.set_cursor(&self.conn, if grabbing { CursorIcon::Grabbing } else { CursorIcon::Default });
        }
        self.flush();
    }
    fn windows(&self) -> Vec<Rc<Window>> {
        self.windows.borrow().iter().filter_map(Weak::upgrade).collect()
    }
    pub(crate) fn window(&self, s: &WlSurface) -> Option<Rc<Window>> {
        self.windows().into_iter().find(|w| w.owns(s))
    }
}
pub(crate) struct DispatchState {
    pub(crate) client: Rc<Client>,
    pub(crate) drops: crate::surface_drop::Drops,
    registry: RegistryState,
    seats: SeatState,
    outputs: OutputState,
    shm: Shm,
    touch: Option<WlTouch>,
    contact: Option<(i32, WlSurface, (f64, f64))>,
    repeat_info: RepeatInfo,
    repeat: Option<(u32, glib::JoinHandle<()>)>,
    keyboard: Option<WlKeyboard>,
    focus: Option<WlSurface>,
    mods: Modifiers,
}
pub fn start() -> bool {
    if started() {
        return true;
    }
    crate::mainloop::init();
    match connect() {
        Ok(()) => true,
        Err(e) => {
            if std::env::var_os("MO_DEBUG").is_some() {
                eprintln!("media-overlay: Wayland: {e}");
            }
            false
        }
    }
}
fn connect() -> Result<(), Box<dyn std::error::Error>> {
    let conn = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<DispatchState>(&conn)?;
    let qh = queue.handle();
    let compositor = CompositorState::bind(&globals, &qh)?;
    let shell = LayerShell::bind(&globals, &qh)?;
    let shm = Shm::bind(&globals, &qh)?;
    // Version 3 reports the compositor-wide modifier list directly.
    let dma = globals.bind(&qh, 3..=3, ()).ok();
    let client = Rc::new(Client {
        subs: SubcompositorState::bind(compositor.wl_compositor().clone(), &globals, &qh)?,
        viewport: globals.bind(&qh, 1..=1, ())?,
        fractional: globals.bind(&qh, 1..=1, ()).ok(),
        pool: RefCell::new(SlotPool::new(4096, &shm)?),
        shm_rgba: Cell::new(false),
        dma,
        imports: Default::default(),
        modifiers: Default::default(),
        windows: Default::default(),
        outputs: Default::default(),
        pointer: Default::default(),
        shell,
        compositor,
        conn: conn.clone(),
        qh: qh.clone(),
    });
    let mut state = DispatchState {
        client: client.clone(),
        drops: crate::surface_drop::Drops::new(&globals, &qh),
        registry: RegistryState::new(&globals),
        seats: SeatState::new(&globals, &qh),
        outputs: OutputState::new(&globals, &qh),
        shm,
        touch: None,
        contact: None,
        repeat_info: RepeatInfo::Disable,
        repeat: None,
        keyboard: None,
        focus: None,
        mods: Modifiers::default(),
    };
    queue.roundtrip(&mut state)?;
    queue.roundtrip(&mut state)?;
    client
        .shm_rgba
        .set(cfg!(target_endian = "little") && state.shm.formats().contains(&wayland_client::protocol::wl_shm::Format::Abgr8888));
    let socket = async_io::Async::new(conn.as_fd().try_clone_to_owned()?)?;
    CLIENT.with(|c| assert!(c.set(client).is_ok()));
    crate::mainloop::spawn(async move {
        loop {
            if queue.dispatch_pending(&mut state).is_err() {
                break;
            }
            state.client.flush();
            let Some(guard) = queue.prepare_read() else { continue };
            if socket.readable().await.is_err() {
                break;
            }
            if let Err(e) = guard.read() {
                if !matches!(e,wayland_client::backend::WaylandError::Io(ref err) if err.kind()==std::io::ErrorKind::WouldBlock) {
                    break;
                }
            }
        }
        crate::mainloop::quit();
    });
    Ok(())
}
impl DispatchState {
    fn refresh(&self, removed: Option<&WlOutput>) {
        let outputs = self
            .outputs
            .outputs()
            .filter(|o| Some(o) != removed)
            .enumerate()
            .filter_map(|(i, o)| {
                let info = self.outputs.info(&o)?;
                let mode = info.modes.iter().find(|m| m.current);
                let (x, y) = info.logical_position.unwrap_or(info.location);
                let (w, h) = info.logical_size.or_else(|| {
                    mode.map(|m| {
                        let (w, h) = m.dimensions;
                        let s = info.scale_factor.max(1);
                        match info.transform {
                            Transform::_90 | Transform::_270 | Transform::Flipped90 | Transform::Flipped270 => (h / s, w / s),
                            _ => (w / s, h / s),
                        }
                    })
                })?;
                let mut mon = HyprMonitor::new(
                    &info.name.unwrap_or_else(|| format!("monitor-{}", info.id)),
                    x.into(),
                    y.into(),
                    w.into(),
                    h.into(),
                );
                mon.focused = i == 0;
                let rate = mode.map_or(0, |m| m.refresh_rate as i64);
                Some((o, mon, if rate > 0 { 1_000_000_000 / rate } else { 0 }))
            })
            .collect();
        self.client.outputs.replace(outputs);
        for w in self.client.windows() {
            w.send(Event::Outputs);
        }
    }
}
impl OutputHandler for DispatchState {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, _: &Q, _: WlOutput) {
        self.refresh(None)
    }
    fn update_output(&mut self, _: &Connection, _: &Q, _: WlOutput) {
        self.refresh(None)
    }
    fn output_destroyed(&mut self, _: &Connection, _: &Q, output: WlOutput) {
        // SCTK removes the output from its list after this callback.
        self.refresh(Some(&output))
    }
}
impl LayerShellHandler for DispatchState {
    fn closed(&mut self, _: &Connection, _: &Q, l: &LayerSurface) {
        if let Some(w) = self.client.window(l.wl_surface()) {
            w.set_visible(false);
            w.send(Event::Closed)
        }
    }
    fn configure(&mut self, _: &Connection, _: &Q, l: &LayerSurface, c: LayerSurfaceConfigure, _: u32) {
        if let Some(w) = self.client.window(l.wl_surface()) {
            w.configure(c.new_size)
        }
    }
}
impl CompositorHandler for DispatchState {
    fn scale_factor_changed(&mut self, _: &Connection, _: &Q, s: &WlSurface, n: i32) {
        if self.client.fractional.is_none() {
            if let Some(w) = self.client.window(s) {
                w.change_scale(n.into())
            }
        }
    }
    fn transform_changed(&mut self, _: &Connection, _: &Q, _: &WlSurface, _: Transform) {}
    fn frame(&mut self, _: &Connection, _: &Q, s: &WlSurface, _: u32) {
        if let Some(w) = self.client.window(s) {
            w.tick()
        }
    }
    fn surface_enter(&mut self, _: &Connection, _: &Q, _: &WlSurface, _: &WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &Q, _: &WlSurface, _: &WlOutput) {}
}
impl Dispatch<WpFractionalScaleV1, WlSurface> for DispatchState {
    fn event(state: &mut Self, _: &WpFractionalScaleV1, e: wp_fractional_scale_v1::Event, s: &WlSurface, _: &Connection, _: &Q) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = e {
            if let Some(w) = state.client.window(s) {
                w.change_scale(scale as f64 / 120.)
            }
        }
    }
}
delegate_noop!(DispatchState:ignore WpViewporter);
delegate_noop!(DispatchState:ignore WpViewport);
delegate_noop!(DispatchState:ignore WpFractionalScaleManagerV1);
impl SeatHandler for DispatchState {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }
    fn new_seat(&mut self, _: &Connection, _: &Q, _: WlSeat) {}
    fn remove_seat(&mut self, _: &Connection, _: &Q, seat: WlSeat) {
        self.drops.remove(&seat);
    }
    fn new_capability(&mut self, _: &Connection, q: &Q, s: WlSeat, c: Capability) {
        self.drops.bind(q, &s);
        if c == Capability::Touch && self.touch.is_none() {
            self.touch = self.seats.get_touch(q, &s).ok();
        }
        if c == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = self.seats.get_keyboard(q, &s, None).ok()
        }
        if c == Capability::Pointer && self.client.pointer.borrow().is_none() {
            self.client.pointer.replace(
                self.seats
                    .get_pointer_with_theme::<Self, SurfaceData>(
                        q,
                        &s,
                        self.shm.wl_shm(),
                        self.client.compositor.create_surface(q),
                        ThemeSpec::System,
                    )
                    .ok(),
            );
        }
    }
    fn remove_capability(&mut self, _: &Connection, _: &Q, _: WlSeat, c: Capability) {
        if c == Capability::Touch {
            self.cancel_touch();
            if let Some(t) = self.touch.take().filter(|t| t.version() >= 3) {
                t.release();
            }
        }
        if c == Capability::Keyboard {
            self.stop_repeat();
            self.repeat_info = RepeatInfo::Disable;
            if let Some(k) = self.keyboard.take().filter(|k| k.version() >= 3) {
                k.release()
            }
            self.focus = None;
            self.mods = Modifiers::default()
        }
        if c == Capability::Pointer {
            self.client.pointer.take();
        }
    }
}
impl DispatchState {
    fn stop_repeat(&mut self) {
        if let Some((_, timer)) = self.repeat.take() {
            timer.abort();
        }
    }

    fn cancel_touch(&mut self) {
        if let Some((_, surface, _)) = self.contact.take() {
            if let Some(w) = self.client.window(&surface) {
                w.send(Event::Cancel);
            }
        }
    }

    fn touch_event(&self, surface: WlSurface, position: (f64, f64), kind: PointerEventKind) {
        if let Some(w) = self.client.window(&surface) {
            w.send(Event::Pointer(PointerEvent { surface, position, kind }, self.mods, true));
        }
    }
}

// The player has a single grab. Keep the first finger as its owner until up or cancel.
impl TouchHandler for DispatchState {
    fn down(
        &mut self,
        _: &Connection,
        _: &Q,
        _: &WlTouch,
        serial: u32,
        time: u32,
        surface: WlSurface,
        id: i32,
        position: (f64, f64),
    ) {
        if self.contact.is_none() {
            self.contact = Some((id, surface.clone(), position));
            self.touch_event(surface, position, PointerEventKind::Press { button: 0x110, time, serial });
        }
    }
    fn motion(&mut self, _: &Connection, _: &Q, _: &WlTouch, time: u32, id: i32, position: (f64, f64)) {
        if let Some((_, surface, last)) = self.contact.as_mut().filter(|c| c.0 == id) {
            *last = position;
            let surface = surface.clone();
            self.touch_event(surface, position, PointerEventKind::Motion { time });
        }
    }
    fn up(&mut self, _: &Connection, _: &Q, _: &WlTouch, serial: u32, time: u32, id: i32) {
        if let Some((_, surface, position)) = self.contact.take_if(|c| c.0 == id) {
            self.touch_event(surface.clone(), position, PointerEventKind::Release { button: 0x110, time, serial });
            self.touch_event(surface, position, PointerEventKind::Leave { serial });
        }
    }
    fn cancel(&mut self, _: &Connection, _: &Q, _: &WlTouch) {
        self.cancel_touch();
    }
    fn shape(&mut self, _: &Connection, _: &Q, _: &WlTouch, _: i32, _: f64, _: f64) {}
    fn orientation(&mut self, _: &Connection, _: &Q, _: &WlTouch, _: i32, _: f64) {}
}

impl KeyboardHandler for DispatchState {
    fn enter(&mut self, _: &Connection, _: &Q, _: &WlKeyboard, s: &WlSurface, _: u32, _: &[u32], _: &[Keysym]) {
        self.stop_repeat();
        self.focus = Some(s.clone())
    }
    fn leave(&mut self, _: &Connection, _: &Q, _: &WlKeyboard, _: &WlSurface, _: u32) {
        self.stop_repeat();
        self.focus = None
    }
    fn update_repeat_info(&mut self, _: &Connection, _: &Q, _: &WlKeyboard, info: RepeatInfo) {
        self.stop_repeat();
        self.repeat_info = info;
    }
    fn press_key(&mut self, _: &Connection, _: &Q, _: &WlKeyboard, _: u32, e: KeyEvent) {
        self.stop_repeat();
        let Some(surface) = self.focus.clone() else { return };
        let Some(w) = self.client.window(&surface) else { return };
        w.send(Event::Key(e.keysym));
        // Only navigation and seeking repeat. A zero rate leaves repeats to the compositor.
        let RepeatInfo::Repeat { rate, delay } = self.repeat_info else { return };
        if !matches!(e.keysym, Keysym::Left | Keysym::Right | Keysym::Up | Keysym::Down) {
            return;
        }
        let weak = Rc::downgrade(&w);
        let timer = crate::mainloop::spawn(async move {
            use std::time::Duration;
            glib::timeout_future(Duration::from_millis(delay.into())).await;
            let period = Duration::from_millis((1000u32 / rate).max(1).into());
            while let Some(w) = weak.upgrade().filter(|w| w.owns(&surface)) {
                w.send(Event::Key(e.keysym));
                drop(w);
                glib::timeout_future(period).await;
            }
        });
        self.repeat = Some((e.raw_code, timer));
    }
    fn repeat_key(&mut self, _: &Connection, _: &Q, _: &WlKeyboard, _: u32, e: KeyEvent) {
        self.stop_repeat();
        if let Some(w) = self.focus.as_ref().and_then(|s| self.client.window(s)) {
            w.send(Event::Key(e.keysym));
        }
    }
    fn release_key(&mut self, _: &Connection, _: &Q, _: &WlKeyboard, _: u32, e: KeyEvent) {
        if self.repeat.as_ref().is_some_and(|(code, _)| *code == e.raw_code) {
            self.stop_repeat();
        }
    }
    fn update_modifiers(&mut self, _: &Connection, _: &Q, _: &WlKeyboard, _: u32, m: Modifiers, _: RawModifiers, _: u32) {
        self.mods = m
    }
}
impl PointerHandler for DispatchState {
    fn pointer_frame(&mut self, _: &Connection, _: &Q, _: &WlPointer, events: &[PointerEvent]) {
        for e in events {
            if let Some(w) = self.client.window(&e.surface) {
                if matches!(e.kind, PointerEventKind::Enter { .. }) {
                    self.client.cursor(false)
                }
                w.send(Event::Pointer(e.clone(), self.mods, false));
            }
        }
    }
}
impl ShmHandler for DispatchState {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}
impl Dispatch<ZwpLinuxDmabufV1, ()> for DispatchState {
    fn event(state: &mut Self, _: &ZwpLinuxDmabufV1, event: zwp_linux_dmabuf_v1::Event, _: &(), _: &Connection, _: &Q) {
        if let zwp_linux_dmabuf_v1::Event::Modifier { format, modifier_hi, modifier_lo } = event {
            if format == overlay_gpu::dmabuf::FOURCC_ABGR8888 {
                state.client.modifiers.borrow_mut().push(((modifier_hi as u64) << 32) | modifier_lo as u64);
            }
        }
    }
}
impl Dispatch<ZwpLinuxBufferParamsV1, ()> for DispatchState {
    fn event(state: &mut Self, p: &ZwpLinuxBufferParamsV1, e: zwp_linux_buffer_params_v1::Event, _: &(), _: &Connection, _: &Q) {
        let mut imports = state.client.imports.borrow_mut();
        match e {
            zwp_linux_buffer_params_v1::Event::Created { buffer } => imports.created(p, buffer),
            zwp_linux_buffer_params_v1::Event::Failed => imports.failed(p),
            _ => {}
        }
        p.destroy();
    }
    wayland_client::event_created_child!(DispatchState,ZwpLinuxBufferParamsV1,[zwp_linux_buffer_params_v1::EVT_CREATED_OPCODE=>(WlBuffer,())]);
}
impl Dispatch<WlBuffer, ()> for DispatchState {
    fn event(state: &mut Self, b: &WlBuffer, _: wayland_client::protocol::wl_buffer::Event, _: &(), _: &Connection, _: &Q) {
        state.client.imports.borrow_mut().released(b)
    }
}
impl ProvidesRegistryState for DispatchState {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}
delegate_registry!(DispatchState);
delegate_seat!(DispatchState);
delegate_keyboard!(DispatchState);
delegate_pointer!(DispatchState);
delegate_touch!(DispatchState);
delegate_output!(DispatchState);
delegate_layer!(DispatchState);
delegate_shm!(DispatchState);
delegate_compositor!(DispatchState);
delegate_subcompositor!(DispatchState);
