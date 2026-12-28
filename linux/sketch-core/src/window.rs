//! GTK3 on the main thread. All window callbacks drop their weak reference on close.
//! A paper window never takes desktop-wide input. Only an explicit screen action
//! creates a layer on the focused monitor and launches the scoped recorder.
use crate::{
    paths::{self, monotonic, Res},
    record::{self, Screen},
    render::Canvas,
    session::Session,
};
use gtk::{
    gdk,
    glib::{self, ControlFlow, Propagation},
    prelude::*,
    Window, WindowType,
};
use libloading::Library;
use std::{
    cell::RefCell,
    env,
    path::PathBuf,
    process::{Command, Stdio},
    rc::{Rc, Weak},
    time::Duration,
};
type State = Rc<RefCell<App>>;
type WeakApp = Weak<RefCell<App>>;

fn notice(s: &str) {
    let _ = Command::new("timeout")
        .args(["-k", "1", "4", "notify-send"])
        .args(["-a", "Grapho", "Grapho", s])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

struct Layer(Library);
impl Layer {
    fn load() -> Option<Self> {
        env::var_os("WAYLAND_DISPLAY")?;
        // All symbols below are declared in gtk-layer-shell.h. Keep the library
        // loaded for GTK's lifetime. The normal paper window needs none of them.
        unsafe {
            let lib = Library::new("libgtk-layer-shell.so.0").ok()?;
            let supported = *lib
                .get::<unsafe extern "C" fn() -> i32>(b"gtk_layer_is_supported\0")
                .ok()?;
            (supported() != 0).then_some(Self(lib))
        }
    }
    fn keyboard(&self, w: &Window, passthrough: bool) {
        // The same symbol was checked when constructing this layer.
        unsafe {
            if let Ok(set) = self
                .0
                .get::<unsafe extern "C" fn(*mut gtk::ffi::GtkWindow, i32)>(
                    b"gtk_layer_set_keyboard_mode\0",
                )
            {
                set(w.as_ptr(), if passthrough { 0 } else { 2 });
            }
        }
    }
    fn setup(&self, w: &Window, monitor: &gdk::Monitor) -> Res<()> {
        type W = *mut gtk::ffi::GtkWindow;
        macro_rules! call{
      ($symbol:literal $(, $t:ty => $val:expr)*) =>{{
        let f=self.0.get::<unsafe extern "C" fn(W,$($t),*)>(concat!("gtk_layer_",$symbol,"\0").as_bytes()).map_err(|_|"Unsupported layer shell version")?;
        f(w.as_ptr(),$($val),*);
      }}
    }
        // SAFETY: GTK owns both objects on this thread, before window realization.
        // Values are OVERLAY=3, ON_DEMAND=2 and all four edges, per gtk-layer-shell.
        unsafe {
            call!("init_for_window");
            call!("set_namespace",*const libc::c_char=>c"local-voice-sketch".as_ptr());
            call!("set_keyboard_mode",i32=>2);
            call!("set_layer",i32=>3);
            call!("set_monitor",*mut gdk::ffi::GdkMonitor=>monitor.as_ptr());
            call!("set_exclusive_zone",i32=>-1);
            for edge in 0..4 {
                call!("set_anchor",i32=>edge,i32=>1);
            }
        }
        Ok(())
    }
}

#[derive(PartialEq, Eq, Debug)]
enum Target {
    Keep,
    Start,
    Close,
}
fn target_check(present: bool, mapped_match: bool, active: bool, waiting: f64) -> Target {
    if !present || (!mapped_match && (active || waiting > 0.5)) {
        Target::Close
    } else if mapped_match && !active {
        Target::Start
    } else {
        Target::Keep
    }
}

struct App {
    session: Session,
    canvas: Canvas,
    screen: Screen,
    paper: Window,
    layer: Option<Window>,
    shell: Option<Layer>,
    target: Option<(String, gdk::Monitor, f64)>,
    publish: bool,
    previous: Option<PathBuf>,
    weak: WeakApp,
    offer: Option<f64>,
    closing: Option<f64>,
    pending_control: Option<(std::process::Child, bool)>,
    stopped: bool,
    animation: bool,
    second: i64,
    blink: i64,
    cursor: &'static str,
}
impl App {
    fn surface(&self) -> &Window {
        self.layer.as_ref().unwrap_or(&self.paper)
    }
    fn ms(&self) -> i64 {
        self.session.ms()
    }
    // Register with GTK only while this surface actually has an animation.
    fn animate(&mut self) {
        if self.animation || self.closing.is_some() || !self.canvas.animating(self.ms()) {
            return;
        }
        self.animation = true;
        let weak = self.weak.clone();
        self.surface().add_tick_callback(move |w, _| {
            let Some(state) = weak.upgrade() else {
                return ControlFlow::Break;
            };
            let Ok(mut a) = state.try_borrow_mut() else {
                return ControlFlow::Continue;
            };
            if a.surface() != w || a.stopped {
                return ControlFlow::Break;
            }
            w.queue_draw();
            if a.closing.is_some() || !a.canvas.animating(a.ms()) {
                a.animation = false;
                return ControlFlow::Break;
            }
            ControlFlow::Continue
        });
    }
    fn region(&self) {
        if let Some(w) = &self.layer {
            if let Some(layer) = &self.shell {
                layer.keyboard(w, self.canvas.passthrough())
            }
            if self.canvas.passthrough() {
                let (x, y, width, height) = self.canvas.toolbar();
                let rect = cairo::RectangleInt::new(x, y, width, height);
                w.input_shape_combine_region(Some(&cairo::Region::create_rectangle(&rect)));
            } else {
                w.input_shape_combine_region(None)
            }
        }
    }
    fn open_screen(&mut self) -> Res<()> {
        let layer = self
            .shell
            .as_ref()
            .ok_or("Screen drawing requires Wayland layer shell")?;
        let (name, x, y) = record::display().ok_or("Could not identify the focused display")?;
        let display = self.paper.display();
        let mut found = (0..display.n_monitors())
            .filter_map(|i| display.monitor(i))
            .filter(|m| {
                let g = m.geometry();
                (g.x(), g.y()) == (x, y)
            });
        let monitor = found.next().ok_or("Focused monitor unavailable")?;
        if found.next().is_some() {
            return Err("Could not choose a unique display".into());
        }
        let w = Window::new(WindowType::Toplevel);
        w.set_title("Grapho screen");
        w.set_decorated(false);
        w.set_app_paintable(true);
        let visual = gtk::prelude::WidgetExt::screen(&w)
            .and_then(|s| s.rgba_visual())
            .ok_or("No transparent screen layer")?;
        w.set_visual(Some(&visual));
        layer.setup(&w, &monitor)?;
        connect(&w, self.weak.clone());
        self.session.paper("sketch", self.canvas.paper_size());
        // Wait for the compositor to assign the actual monitor. Never start on
        // an unnamed output, an unmapped layer or a different monitor.
        self.target = Some((name, monitor, monotonic()));
        self.offer = None;
        self.animation = false;
        self.layer = Some(w.clone());
        self.cursor = "";
        w.show_all();
        self.paper.hide();
        let weak = self.weak.clone();
        glib::idle_add_local_once(move || {
            if let Some(s) = weak.upgrade() {
                if let Ok(mut app) = s.try_borrow_mut() {
                    if app.check_target().is_err() {
                        app.failure();
                    }
                }
            }
        });
        Ok(())
    }
    fn check_target(&mut self) -> Res<()> {
        let (Some(w), Some((name, target, start))) = (&self.layer, &self.target) else {
            return Ok(());
        };
        if self.pending_control.is_some() || self.closing.is_some() || self.stopped {
            return Ok(());
        }
        let display = w.display();
        let present =
            (0..display.n_monitors()).any(|i| display.monitor(i).as_ref() == Some(target));
        let matched = w
            .window()
            .and_then(|win| display.monitor_at_window(&win))
            .as_ref()
            == Some(target);
        let action = target_check(
            present,
            w.is_mapped() && matched,
            self.screen.active(),
            monotonic() - start,
        );
        match action {
            Target::Keep => return Ok(()),
            Target::Start => {
                if self.screen.start(&mut self.session, name.clone()).is_ok() {
                    return Ok(());
                }
            }
            Target::Close => {}
        }
        self.canvas.action("back", self.ms());
        self.dispatch(None)?;
        self.canvas
            .message("Screen unavailable. Check the display, recording tools and free space.");
        Ok(())
    }
    fn close_screen(&mut self) -> Res<()> {
        self.target = None;
        self.screen.stop(&mut self.session)?;
        if let Some(w) = self.layer.take() {
            self.animation = false;
            w.hide();
            // Destroy after the event callback that requested the switch returns.
            glib::idle_add_local_once(move || w.close());
            self.cursor = "";
            if self.closing.is_none() {
                self.paper.show_all();
                self.paper.present();
                self.paper.queue_draw();
            }
        }
        Ok(())
    }
    fn events(&mut self) -> Res<()> {
        for e in self.canvas.take_events() {
            let action = e["action"].as_str().unwrap_or("").to_owned();
            let paper = e["surface"] == "sketch";
            let size = self.canvas.paper_size();
            let edit = paper && matches!(action.as_str(), "undo" | "redo" | "clear");
            if edit && action != "redo" {
                self.session.paper(&format!("before {action}"), size);
            }
            let label = e["tool"].as_str().unwrap_or(&action).to_string();
            let id = self.session.push(e)?;
            if edit {
                self.session.paper(&format!("after {action}"), size);
            }
            if !paper && self.screen.active() {
                self.screen.schedule(label, id);
            }
        }
        Ok(())
    }
    fn dispatch(&mut self, button: Option<&gdk::EventButton>) -> Res<()> {
        if self.layer.is_some() && !self.canvas.screen() {
            self.close_screen()?;
        }
        self.events()?;
        if self.canvas.screen() && self.layer.is_none() {
            if let Err(error) = self.open_screen() {
                self.canvas.action("back", self.ms());
                self.canvas.take_events();
                self.canvas.message(&error);
            }
        }
        for s in self.canvas.take_actions() {
            match s.as_str() {
                "drag" => {
                    if let Some(ev) = button {
                        let (x, y) = ev.root();
                        self.paper.begin_move_drag(
                            ev.button() as i32,
                            x as i32,
                            y as i32,
                            ev.time(),
                        );
                    }
                }
                "resume" => {
                    if let Some(prev) = self.previous.take() {
                        match self.session.resume(&prev) {
                            Ok(()) => self.canvas.restore(&self.session.events),
                            Err(_) => self.canvas.message("Could not open the previous paper"),
                        }
                    }
                }
                "finish" | "cancel" => {
                    self.control(s == "cancel")?;
                }
                _ => {}
            }
        }
        self.region();
        self.surface().queue_draw();
        Ok(())
    }
    fn control(&mut self, cancel: bool) -> Res<()> {
        if self.closing.is_some() || self.stopped || self.pending_control.is_some() {
            return Ok(());
        }
        // Capture must not wait for ASR or a hung dictation helper. Preserve
        // final overlay marks on success and leave the screen on a failed stop.
        if self.screen.active() {
            self.canvas.action("flush", self.ms());
            self.events()?;
            self.screen.stop(&mut self.session)?;
        }
        if !self.session.standalone && paths::dictation() == "recording" {
            let op = if cancel { "cancel" } else { "stop" };
            let marker = self.session.path.join(op);
            paths::json_file(&marker, &serde_json::json!(monotonic()))?;
            let tool = env::var_os("LOCAL_VOICE_VOXTYPE").unwrap_or_else(|| "voxtype".into());
            match Command::new("timeout")
                .args(["-k", "1", "3"])
                .arg(tool)
                .args(["--quiet", "record", op])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                Ok(child) => {
                    self.pending_control = Some((child, cancel));
                    self.canvas.message("Finishing recording…");
                }
                Err(_) => {
                    let _ = std::fs::remove_file(marker);
                    self.failed_control()?;
                }
            }
            self.surface().queue_draw();
            return Ok(());
        }
        if cancel {
            self.cancel();
            Ok(())
        } else {
            self.freeze()
        }
    }
    fn failed_control(&mut self) -> Res<()> {
        if self.canvas.screen() {
            self.canvas.action("back", self.ms());
            self.close_screen()?;
            self.events()?;
        }
        self.canvas.message("Press F5 to finish");
        self.surface().queue_draw();
        Ok(())
    }
    fn freeze(&mut self) -> Res<()> {
        if self.closing.is_some() {
            return Ok(());
        }
        self.session.duration = Some(self.ms());
        self.closing = Some(monotonic());
        self.canvas.action("flush", self.ms());
        self.events()?;
        self.close_screen()?;
        self.session.paper("last sketch", self.canvas.paper_size());
        self.canvas.message("Saving…");
        self.paper.queue_draw();
        Ok(())
    }
    fn cancel(&mut self) {
        self.screen = Screen::default();
        self.session.cancel();
        self.quit();
    }
    fn quit(&mut self) {
        // On SIGINT/SIGTERM interrupt capture before joining any pending PNG work.
        let _ = self.screen.stop(&mut self.session);
        self.stopped = true;
        if gtk::main_level() > 0 {
            gtk::main_quit();
        }
    }
    fn failure(&mut self) {
        self.screen = Screen::default();
        notice("The sketch could not be saved. Check the recovery folder in your local sketches.");
        self.quit();
    }
    fn update(&mut self) -> Res<()> {
        self.check_target()?;
        let flushed = match self.screen.poll(&self.session) {
            Ok(done) => done,
            Err(_) if self.screen.active() => {
                self.canvas.action("back", self.ms());
                self.dispatch(None)?;
                self.canvas
                    .message("Capture stopped. Check tools or disk space.");
                false
            }
            Err(e) => return Err(e),
        };
        let state = if self.session.standalone {
            String::from("recording")
        } else {
            paths::dictation()
        };
        // Keep GTK responsive even if the optional recording helper hangs.
        if let Some((child, cancel)) = &mut self.pending_control {
            let cancel = *cancel;
            let ok = match child.try_wait() {
                Ok(None) => return Ok(()),
                Ok(Some(status)) => status.success(),
                Err(_) => false,
            };
            self.pending_control = None;
            if !ok && state == "recording" {
                let _ = std::fs::remove_file(self.session.path.join(if cancel {
                    "cancel"
                } else {
                    "stop"
                }));
                self.failed_control()?;
                return Ok(());
            }
            if cancel {
                self.cancel();
                return Ok(());
            }
            // Recheck the recorder queue on the next tick before touching media.
            return self.freeze();
        }
        if self.session.path.join("cancel").exists() {
            self.cancel();
            return Ok(());
        }
        if let Some(at) = self.closing {
            let elapsed = monotonic() - at;
            let has_text = self.session.path.join("transcript.txt").is_file();
            if flushed
                && (self.session.standalone
                    || has_text
                    || ((state == "idle" || state == "unavailable") && elapsed >= 0.35)
                    || elapsed >= 615.0)
            {
                // Unmap immediately. All potentially slow finalization happens
                // after leaving the GTK loop, with the single-writer lock held.
                self.publish = true;
                self.paper.hide();
                self.paper.display().flush();
                self.quit();
            }
            return Ok(());
        }
        if !self.session.standalone
            && ((!state.is_empty() && state != "recording") || self.ms() > 425000)
        {
            if state == "idle"
                && self.ms() < 418000
                && !["speech.json", "transcript.txt", "stop"]
                    .iter()
                    .any(|n| self.session.path.join(n).exists())
            {
                self.cancel();
                return Ok(());
            }
            self.freeze()?;
            return Ok(());
        }
        if self.offer.is_some_and(|t| t <= monotonic()) {
            self.offer = None;
            if self.layer.is_none() && !self.paper.is_active() {
                self.canvas.action("offer", self.ms());
                self.paper.queue_draw();
            }
        }
        self.session.captions()?;
        let ms = self.ms();
        self.canvas.tick(ms);
        self.events()?;
        if self
            .screen
            .snapshot(&mut self.session, self.canvas.passthrough())
            .is_err()
        {
            self.canvas.message("Could not save a screenshot")
        }
        if self.canvas.typing() && self.blink != ms / 530 {
            self.blink = ms / 530;
            self.surface().queue_draw();
        } else if self.second != ms / 1000 || !self.session.standalone {
            self.second = ms / 1000;
            let (x, y, w, h) = self.canvas.toolbar();
            self.surface().queue_draw_area(x, y, w, h);
        }
        Ok(())
    }
}
fn on(state: &WeakApp, w: &Window, cb: impl FnOnce(&mut App) -> Res<()>) {
    if let Some(state) = state.upgrade() {
        if let Ok(mut a) = state.try_borrow_mut() {
            if a.closing.is_none()
                && a.pending_control.is_none()
                && !a.stopped
                && w == a.surface()
                && cb(&mut a).is_err()
            {
                a.failure();
            }
        }
    }
}
fn connect(w: &Window, state: WeakApp) {
    use gdk::{EventMask as E, ModifierType as M, ScrollDirection as S};
    w.add_events(
        E::BUTTON_PRESS_MASK
            | E::BUTTON_RELEASE_MASK
            | E::POINTER_MOTION_MASK
            | E::LEAVE_NOTIFY_MASK
            | E::SCROLL_MASK
            | E::SMOOTH_SCROLL_MASK
            | E::KEY_PRESS_MASK
            | E::FOCUS_CHANGE_MASK,
    );
    let z = state.clone();
    w.connect_draw(move |w, ctx| {
        if let Some(state) = z.upgrade() {
            if let Ok(mut a) = state.try_borrow_mut() {
                if w == a.surface() && !a.stopped {
                    let size = w.allocation();
                    let ms = a.ms();
                    a.canvas.draw(ctx, size.width(), size.height(), ms);
                    a.animate();
                }
            }
        }
        Propagation::Stop
    });
    let z = state.clone();
    w.connect_size_allocate(move |w, size| {
        on(&z, w, |a| {
            a.canvas.resize(size.width(), size.height(), a.ms());
            a.region();
            Ok(())
        });
    });
    let z = state.clone();
    w.connect_button_press_event(move |w, e| {
        if e.event_type() == gdk::EventType::ButtonPress {
            on(&z, w, |a| {
                let (x, y) = e.position();
                if e.state().contains(M::SHIFT_MASK) {
                    a.canvas.press_shift(x, y, e.button(), true, a.ms());
                } else {
                    a.canvas.press(x, y, e.button(), a.ms());
                }
                a.dispatch(Some(e))
            });
        }
        Propagation::Stop
    });
    let z = state.clone();
    w.connect_motion_notify_event(move |w, e| {
        on(&z, w, |a| {
            let (x, y) = e.position();
            a.canvas.motion(x, y, a.ms());
            match a.canvas.take_damage() {
                Some((x, y, width, height)) if width > 0 && height > 0 => {
                    w.queue_draw_area(x, y, width, height)
                }
                None => w.queue_draw(),
                _ => (),
            }
            let cursor = a.canvas.cursor();
            if cursor != a.cursor {
                if let Some(target) = w.window() {
                    target.set_cursor(gdk::Cursor::from_name(&w.display(), cursor).as_ref());
                    a.cursor = cursor;
                }
            }
            Ok(())
        });
        Propagation::Stop
    });
    let z = state.clone();
    w.connect_leave_notify_event(move |w, _| {
        on(&z, w, |a| {
            a.canvas.action("leave", a.ms());
            w.queue_draw();
            Ok(())
        });
        Propagation::Proceed
    });
    let z = state.clone();
    w.connect_button_release_event(move |w, e| {
        on(&z, w, |a| {
            let (x, y) = e.position();
            a.canvas.release(x, y, e.button(), a.ms());
            a.dispatch(None)
        });
        Propagation::Stop
    });
    let z = state.clone();
    w.connect_scroll_event(move |w, e| {
        on(&z, w, |a| {
            let (x, y) = e.position();
            let (mut dx, mut dy) = match e.direction() {
                S::Down => (0., 1.),
                S::Up => (0., -1.),
                S::Left => (-1., 0.),
                S::Right => (1., 0.),
                _ => e.delta(),
            };
            let ctrl = e.state().contains(M::CONTROL_MASK);
            if !ctrl && e.state().contains(M::SHIFT_MASK) && dx == 0. {
                std::mem::swap(&mut dx, &mut dy)
            }
            a.canvas.scroll(dx, dy, ctrl, x, y, a.ms());
            a.dispatch(None)
        });
        Propagation::Stop
    });
    let z = state.clone();
    w.connect_key_press_event(move |w, e| {
        on(&z, w, |a| {
            let ctrl = e.state().contains(M::CONTROL_MASK);
            let shift = e.state().contains(M::SHIFT_MASK);
            let key = e
                .keyval()
                .to_unicode()
                .filter(|c| !c.is_control())
                .map(|c| c.to_string())
                .unwrap_or_else(|| e.keyval().name().unwrap_or_default().to_string());
            if ctrl && key.eq_ignore_ascii_case("v") && a.canvas.typing() {
                // GTK fetches the text asynchronously. Do not paste into a later tool.
                let slot = z.clone();
                let widget = w.clone();
                gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD).request_text(move |_, text| {
                    if let Some(t) = text {
                        on(&slot, &widget, |a| {
                            if a.canvas.typing() {
                                a.canvas.paste(t);
                                widget.queue_draw()
                            }
                            Ok(())
                        });
                    }
                });
                return Ok(());
            }
            a.canvas.key(&key, ctrl, shift, a.ms());
            a.dispatch(None)
        });
        Propagation::Stop
    });
    let z = state.clone();
    w.connect_focus_out_event(move |w, _| {
        on(&z, w, |a| {
            if a.layer.is_none() {
                a.offer = Some(monotonic() + 0.6)
            }
            Ok(())
        });
        Propagation::Proceed
    });
    let z = state.clone();
    w.connect_focus_in_event(move |w, _| {
        on(&z, w, |a| {
            a.offer = None;
            Ok(())
        });
        Propagation::Proceed
    });
    w.connect_delete_event(move |w, _| {
        if let Some(st) = state.upgrade() {
            if let Ok(mut a) = st.try_borrow_mut() {
                if a.stopped || w != a.surface() {
                    return Propagation::Proceed;
                }
                if a.control(false).is_err() {
                    a.failure()
                }
            }
        } else {
            return Propagation::Proceed;
        }
        Propagation::Stop
    });
}
fn create(start: Option<f64>) -> Res<State> {
    let shell = Layer::load();
    let previous = paths::latest_paper();
    let session = Session::new(start)?;
    let paper = Window::new(WindowType::Toplevel);
    paper.set_title("Grapho");
    paper.set_default_size(980, 640);
    paper.set_size_request(320, 300);
    paper.set_decorated(false);
    paper.set_app_paintable(true);
    let mut canvas = Canvas::new(start.is_none());
    canvas.set_resumable(previous.is_some());
    canvas.set_screen_available(shell.is_some());
    let s = Rc::new_cyclic(|weak| {
        RefCell::new(App {
            session,
            canvas,
            screen: Screen::default(),
            paper: paper.clone(),
            layer: None,
            shell,
            target: None,
            publish: false,
            previous,
            weak: weak.clone(),
            offer: None,
            closing: None,
            stopped: false,
            pending_control: None,
            animation: false,
            second: -1,
            blink: -1,
            cursor: "",
        })
    });
    connect(&paper, Rc::downgrade(&s));
    paper.show_all();
    paper.present();
    Ok(s)
}
pub fn open(start: Option<f64>) -> Res<()> {
    let _lock = paths::lock()?;
    glib::set_prgname(Some("local-voice-sketch"));
    gtk::init().map_err(|_| "No GTK display available for Grapho")?;
    let state = create(start)?;
    let weak = Rc::downgrade(&state);
    glib::timeout_add_local(Duration::from_millis(80), move || {
        let Some(s) = weak.upgrade() else {
            return ControlFlow::Break;
        };
        if let Ok(mut a) = s.try_borrow_mut() {
            if a.stopped {
                return ControlFlow::Break;
            }
            if a.update().is_err() {
                a.failure();
                return ControlFlow::Break;
            }
        }
        ControlFlow::Continue
    });
    for sig in [libc::SIGTERM, libc::SIGINT] {
        let weak = Rc::downgrade(&state);
        glib::unix_signal_add_local_once(sig, move || {
            if let Some(s) = weak.upgrade() {
                if let Ok(mut a) = s.try_borrow_mut() {
                    a.quit();
                }
            }
        });
    }
    gtk::main();
    let mut app = Rc::try_unwrap(state)
        .map_err(|_| "Could not release the sketch window")?
        .into_inner();
    if app.publish {
        let muxed = record::finish_audio(&app.session);
        let saved = app
            .session
            .finish()
            .inspect_err(|_| notice("Could not save the sketch. A recovery folder was kept."))?;
        let text = saved.clipboard();
        if muxed {
            notice(text)
        } else {
            notice(&format!("{text} A clip or its audio was unavailable."))
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recording_requires_the_requested_monitor() {
        assert_eq!(target_check(true, false, false, 0.05), Target::Keep);
        assert_eq!(target_check(true, false, false, 0.6), Target::Close);
        assert_eq!(target_check(true, true, false, 0.1), Target::Start);
        assert_eq!(target_check(true, true, true, 1.), Target::Keep);
        assert_eq!(target_check(true, false, true, 0.1), Target::Close);
        assert_eq!(target_check(false, true, true, 0.1), Target::Close);
    }
    /// Run only through benchmarks/sketch_linux_gtk.py, using a private Broadway
    /// display. No test signal can be sent to the user's real window manager.
    #[test]
    #[ignore = "private virtual GTK display required"]
    fn gtk_paper_and_signal_routing() {
        assert_eq!(env::var("GDK_BACKEND").as_deref(), Ok("broadway"));
        assert!(env::var_os("DISPLAY").is_none() && env::var_os("WAYLAND_DISPLAY").is_none());
        let root = PathBuf::from(env::var_os("VOICE_SKETCH_TEST_ROOT").unwrap());
        assert!(paths::runtime().starts_with(&root) && paths::sketches().starts_with(&root));
        assert_eq!(env::var("GDK_GL").unwrap(), "disable");
        let _lock = paths::lock().unwrap();
        gtk::init().unwrap();
        let state = create(None).unwrap();
        let window = state.borrow().paper.clone();
        for _ in 0..60 {
            if gtk::events_pending() {
                gtk::main_iteration_do(false);
            } else {
                std::thread::sleep(Duration::from_millis(2))
            }
        }
        assert!(window.is_realized());
        for _ in 0..110 {
            while gtk::events_pending() {
                gtk::main_iteration_do(false);
            }
            std::thread::sleep(Duration::from_millis(4));
        }
        assert!(
            !state.borrow().animation,
            "an idle board must release its GTK frame callback"
        );
        assert!(state.borrow().session.events.is_empty());
        assert!(state.borrow().shell.is_none());
        assert!(state.borrow().canvas.paper_size().0 > 200);
        let button = |down: bool, x: f64, y: f64, n: u32| {
            let mut ev = gdk::Event::new(if down {
                gdk::EventType::ButtonPress
            } else {
                gdk::EventType::ButtonRelease
            });
            let b: &mut gdk::ffi::GdkEventButton =
                ev.downcast_mut::<gdk::EventButton>().unwrap().as_mut();
            b.x = x;
            b.y = y;
            b.button = n;
            assert!(window.emit_by_name::<bool>(
                if down {
                    "button-press-event"
                } else {
                    "button-release-event"
                },
                &[&ev]
            ));
        };
        let motion = |x: f64, y: f64| {
            let mut ev = gdk::Event::new(gdk::EventType::MotionNotify);
            let m: &mut gdk::ffi::GdkEventMotion =
                ev.downcast_mut::<gdk::EventMotion>().unwrap().as_mut();
            m.x = x;
            m.y = y;
            assert!(window.emit_by_name::<bool>("motion-notify-event", &[&ev]));
        };
        button(true, 140., 160., 1);
        motion(202., 209.);
        button(false, 245., 295., 1);
        assert_eq!(
            state.borrow().session.events[0]["points"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
        button(true, 165., 180., 3);
        button(false, 165., 180., 3);
        assert_eq!(state.borrow().session.events[1]["action"], "undo");
        button(true, 205., 244., 1);
        motion(255., 266.);
        button(false, 295., 207., 1);
        button(true, 205., 244., 2);
        motion(155., 166.);
        button(false, 155., 166., 2);
        let mut a = state.borrow_mut();
        let ms = a.ms() + 340;
        a.canvas.tick(ms);
        a.events().unwrap();
        assert_eq!(a.session.events.last().unwrap()["action"], "view");
        a.canvas.action("screen", ms);
        a.dispatch(None).unwrap();
        assert!(a.layer.is_none() && !a.screen.active());
        a.freeze().unwrap();
        let data = a.session.finish().unwrap();
        assert!(data.id.is_some());
        assert!(a.session.path.join("manifest.json").is_file());
        assert!(a.session.events.iter().all(|e| e["surface"] == "sketch"));
        assert!(paths::live(true).is_none());
        a.stopped = true;
        drop(a);
        let display = window.display();
        window.close();
        drop(state);
        // A deliberately slow mock must not block GTK while the stop is pending.
        let test_tool = root.join("fake-voxtype");
        std::fs::write(&test_tool, "#!/bin/sh\nsleep 0.35\nexit 1\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&test_tool, std::fs::Permissions::from_mode(0o700)).unwrap();
        env::set_var("LOCAL_VOICE_VOXTYPE", &test_tool);
        std::fs::create_dir_all(root.join("voxtype")).unwrap();
        std::fs::write(root.join("voxtype/state"), "recording").unwrap();
        let dict = create(Some(monotonic())).unwrap();
        let mut a = dict.borrow_mut();
        let bin = root.join("fake-bin");
        std::fs::create_dir(&bin).unwrap();
        for name in ["timeout", "setpriv", "sleep"] {
            std::os::unix::fs::symlink(PathBuf::from("/usr/bin").join(name), bin.join(name))
                .unwrap();
        }
        for name in ["wf-recorder", "grim", "ffmpeg"] {
            let fake = bin.join(name);
            std::fs::write(&fake, "#!/bin/sh\nexec /usr/bin/sleep 9\n").unwrap();
            std::fs::set_permissions(fake, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        // All executables on this PATH are inert stand-ins or process utilities.
        env::set_var("PATH", &bin);
        let app = &mut *a;
        app.screen.start(&mut app.session, "FAKE-1".into()).unwrap();
        assert!(app.screen.active());
        app.screen.schedule("box".into(), Some("b1".into()));
        let start = std::time::Instant::now();
        a.control(false).unwrap();
        assert!(!a.screen.active());
        assert_eq!(a.session.events.last().unwrap()["action"], "stop");
        assert!(a.pending_control.is_some());
        assert!(start.elapsed() < Duration::from_millis(250));
        a.update().unwrap();
        assert!(a.pending_control.is_some());
        for _ in 0..100 {
            if a.pending_control.is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(12));
            a.update().unwrap();
        }
        assert!(a.pending_control.is_none() && a.closing.is_none());
        assert!(!a.session.path.join("stop").exists());
        // Successful helper, early transcript and delayed recorder exit. The
        // first poll may freeze but cannot publish before the process reaps.
        std::fs::write(&test_tool, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::write(bin.join("wf-recorder"),"#!/bin/sh\nfor file do :; done\ntrap 'sleep .35; printf final >> \"$file\"; exit 0' INT\nprintf start > \"$file\"\nwhile true; do sleep .025; done\n").unwrap();
        let app = &mut *a;
        app.screen.start(&mut app.session, "FAKE-2".into()).unwrap();
        let clip = app.session.path.join("screen-02.mkv");
        for _ in 0..100 {
            if clip.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(clip.exists());
        paths::atomic(&app.session.path.join("transcript.txt"), b"synthetic").unwrap();
        app.control(false).unwrap();
        for _ in 0..50 {
            std::thread::sleep(Duration::from_millis(5));
            app.update().unwrap();
            if app.closing.is_some() {
                break;
            }
        }
        assert!(app.closing.is_some() && !app.stopped);
        assert!(!app.session.path.join("manifest.json").exists());
        for _ in 0..200 {
            if app.screen.poll(&app.session).unwrap() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(std::fs::read(&clip).unwrap(), b"startfinal");
        a.cancel();
        let paper = a.paper.clone();
        drop(a);
        paper.close();
        drop(dict);
        while gtk::events_pending() {
            gtk::main_iteration_do(false);
        }
        display.sync();
        drop(window);
        drop(paper);
        display.sync();
        for _ in 0..12 {
            while gtk::events_pending() {
                gtk::main_iteration_do(false);
            }
            std::thread::sleep(Duration::from_millis(3));
        }
    }
}
