//! Pruebas de la interfaz real: `LUMBRA_GUION="wait 3000; key Down; shot inicio; quit"` con capturas en `LUMBRA_OUT`.
use crate::app::App;
use lumbra_mpv::Player;
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, Timer, TimerMode};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

#[derive(Default)]
struct Frames { last: Option<Instant>, millis: Vec<f32>, video: u32 }
thread_local!(static FRAMES: RefCell<Frames> = RefCell::default());

type ReadPixels = unsafe extern "system" fn(i32, i32, i32, i32, u32, u32, *mut std::ffi::c_void);
thread_local! {
    static READ: std::cell::Cell<Option<ReadPixels>> = const { std::cell::Cell::new(None) };
    static WANTED: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}
pub fn setup(proc: &dyn Fn(&std::ffi::CStr) -> *const std::ffi::c_void) {
    let p = proc(c"glReadPixels");
    // SAFETY: puntero de glReadPixels entregado por el propio contexto; la firma es la de OpenGL.
    if !p.is_null() { READ.set(Some(unsafe { std::mem::transmute::<*const std::ffi::c_void, ReadPixels>(p) })) }
}
/// Guarda el fotograma ya compuesto, vídeo incluido, que "shot" no recoge.
fn save_frame(size: slint::PhysicalSize) {
    let (Some(path), Some(read)) = (WANTED.take(), READ.get()) else { return };
    let (w, h) = (size.width as usize, size.height as usize);
    let mut px = vec![0u8; w * h * 4];
    // SAFETY: contexto activo durante el aviso de dibujo y búfer de w*h píxeles RGBA (0x1908) de un byte (0x1401).
    unsafe { read(0, 0, w as i32, h as i32, 0x1908, 0x1401, px.as_mut_ptr().cast()) }
    let rgb: Vec<u8> = px.chunks_exact(w * 4).rev().flat_map(|r| r.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]])).collect();
    let _ = image::save_buffer(path, &rgb, size.width, size.height, image::ExtendedColorType::Rgb8);
}

pub fn frame(size: Option<slint::PhysicalSize>) {
    if let Some(s) = size { save_frame(s) }
    FRAMES.with_borrow_mut(|f| { let now = Instant::now(); if let Some(l) = f.last.replace(now) { f.millis.push((now - l).as_secs_f32() * 1000.0) } })
}
pub fn video_frame(fresh: bool) { FRAMES.with_borrow_mut(|f| f.video += u32::from(fresh)) }

fn report(name: &str) -> String {
    FRAMES.with_borrow_mut(|f| {
        let (mut m, video) = (std::mem::take(&mut f.millis), std::mem::take(&mut f.video));
        f.last = None;
        // Las pausas largas son reposo, no lentitud.
        m.retain(|v| *v < 250.0);
        if m.is_empty() { return format!("{name}: sin fotogramas\n") }
        m.sort_by(f32::total_cmp);
        let at = |p: f32| m[((m.len() - 1) as f32 * p) as usize];
        format!("{name}: {} fotogramas, {:.0} fps, p50 {:.1} ms, p99 {:.1} ms, max {:.1} ms, >16,7 ms: {}, video nuevos: {video}\n",
            m.len(), m.len() as f32 * 1000.0 / m.iter().sum::<f32>(), at(0.5), at(0.99), at(1.0), m.iter().filter(|v| **v > 16.7).count())
    })
}

fn stats(p: &Player) -> String {
    ["hwdec-current", "video-codec", "video-params/w", "video-params/h", "frame-drop-count", "decoder-frame-drop-count", "aid", "sid", "time-pos"].iter().map(|k| format!("  {k} = {}\n", p.get(k).unwrap_or_default())).collect()
}

pub fn start(app: &Rc<App>) -> Option<Timer> {
    let mut steps: VecDeque<String> = std::env::var("LUMBRA_GUION").ok()?.split(';').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
    let out = PathBuf::from(std::env::var_os("LUMBRA_OUT").unwrap_or_else(|| ".".into()));
    let _ = std::fs::write(out.join("pid.txt"), std::process::id().to_string());
    let (weak, timer) = (Rc::downgrade(app), Timer::default());
    let mut mouse = slint::LogicalPosition::default();
    let (mut until, mut log) = (Instant::now(), String::new());
    timer.start(TimerMode::Repeated, Duration::from_millis(15), move || {
        let Some(app) = weak.upgrade() else { return };
        if Instant::now() < until { return }
        let Some(step) = steps.pop_front() else { return };
        let (cmd, arg) = step.split_once(' ').unwrap_or((&step, ""));
        let send = |t: slint::SharedString| {
            app.ui.window().dispatch_event(WindowEvent::KeyPressed { text: t.clone() });
            app.ui.window().dispatch_event(WindowEvent::KeyReleased { text: t });
        };
        match cmd {
            "wait" => until = Instant::now() + Duration::from_millis(arg.parse().unwrap_or(0)),
            "key" => {
                let (name, times) = arg.split_once(" x").map_or((arg, 1), |(n, t)| (n, t.parse().unwrap_or(1)));
                send(match name { "Up" => Key::UpArrow.into(), "Down" => Key::DownArrow.into(), "Left" => Key::LeftArrow.into(), "Right" => Key::RightArrow.into(), "Enter" => Key::Return.into(), "Esc" => Key::Escape.into(), "Del" => Key::Delete.into(), k => k.into() });
                if times > 1 { steps.push_front(format!("key {name} x{}", times - 1)) }
                until = Instant::now() + Duration::from_millis(110);
            }
            // Ratón, en píxeles lógicos: "move x y", "click x y" y "wheel dx dy" sobre el último punto.
            "move" | "click" | "wheel" => {
                let n: Vec<f32> = arg.split(' ').filter_map(|v| v.parse().ok()).collect();
                let &[x, y] = n.as_slice() else { log += &format!("faltan coordenadas: {step}\n"); return };
                let w = app.ui.window();
                if cmd == "wheel" { w.dispatch_event(WindowEvent::PointerScrolled { position: mouse, delta_x: x, delta_y: y }) }
                else { mouse = slint::LogicalPosition::new(x, y); w.dispatch_event(WindowEvent::PointerMoved { position: mouse }) }
                if cmd == "click" {
                    let button = slint::platform::PointerEventButton::Left;
                    w.dispatch_event(WindowEvent::PointerPressed { position: mouse, button });
                    w.dispatch_event(WindowEvent::PointerReleased { position: mouse, button });
                }
                until = Instant::now() + Duration::from_millis(110);
            }
            // Dedo: "drag x1 y1 x2 y2" arrastra en diez pasos.
            "drag" => {
                let n: Vec<f32> = arg.split(' ').filter_map(|v| v.parse().ok()).collect();
                let &[x1, y1, x2, y2] = n.as_slice() else { log += &format!("faltan coordenadas: {step}\n"); return };
                let button = slint::platform::PointerEventButton::Left;
                let at = |k: f32| slint::LogicalPosition::new(x1 + (x2 - x1) * k, y1 + (y2 - y1) * k);
                app.ui.window().dispatch_event(WindowEvent::PointerMoved { position: at(0.0) });
                app.ui.window().dispatch_event(WindowEvent::PointerPressed { position: at(0.0), button });
                steps.push_front(format!("up {x2} {y2}"));
                for i in (1..=10).rev() { let p = at(i as f32 / 10.0); steps.push_front(format!("to {} {}", p.x, p.y)); }
            }
            "to" | "up" => {
                let n: Vec<f32> = arg.split(' ').filter_map(|v| v.parse().ok()).collect();
                let &[x, y] = n.as_slice() else { return };
                let position = slint::LogicalPosition::new(x, y);
                app.ui.window().dispatch_event(if cmd == "to" { WindowEvent::PointerMoved { position } } else { WindowEvent::PointerReleased { position, button: slint::platform::PointerEventButton::Left } });
                until = Instant::now() + Duration::from_millis(16);
            }
            "text" => for c in arg.chars() { send(c.to_string().into()) },
            // El último código de seis cifras que haya escrito el servidor de cuentas de prueba.
            "code" => for c in std::fs::read_to_string(arg).unwrap_or_default().trim().chars().rev().take(6).collect::<Vec<_>>().into_iter().rev() { send(c.to_string().into()) },
            // El código para otro equipo, de una prueba a otra: "give fichero" lo guarda y "type fichero" lo escribe.
            "give" => { let _ = std::fs::write(arg, app.st.borrow().giving.as_ref().map_or("", |g| &g.0)); }
            "type" => for c in std::fs::read_to_string(arg).unwrap_or_default().trim().chars() { send(c.to_string().into()) },
            "shot" => match app.ui.window().take_snapshot() {
                Ok(b) => { let _ = image::save_buffer(out.join(format!("{arg}.png")), b.as_bytes(), b.width(), b.height(), image::ExtendedColorType::Rgba8); }
                Err(e) => log += &format!("captura {arg}: {e}\n"),
            },
            "frame" => { WANTED.set(Some(out.join(format!("{arg}.png")))); app.ui.window().request_redraw(); until = Instant::now() + Duration::from_millis(300); }
            "size" => { let n: Vec<f32> = arg.split(' ').filter_map(|v| v.parse().ok()).collect(); if let &[w, h] = n.as_slice() { app.ui.window().set_size(slint::LogicalSize::new(w, h)) } until = Instant::now() + Duration::from_millis(400) }
            // Ficha de una obra sin buscarla: "open id tipo nombre".
            "open" => { let p: Vec<&str> = arg.splitn(3, ' ').collect(); if let &[id, kind, name] = p.as_slice() { app.open_item(crate::shelf::Card { id: id.into(), kind: kind.into(), name: name.into(), ..Default::default() }) } }
            // Salas: "room new" crea una, "room save fichero" guarda su código y "room join fichero" entra.
            "room" => match arg.split_once(' ') { Some(("save", f)) => { let _ = std::fs::write(f, app.ui.global::<crate::Room>().get_code().as_str()); } Some(("join", f)) => app.enter_room(std::fs::read_to_string(f).ok().as_deref()), _ => app.enter_room(None) },
            // Mando: "remote offer", "remote press up", "remote text algo", "remote bring", "remote send 0" y "remote log nombre".
            "remote" => match arg.split_once(' ').unwrap_or((arg, "")) {
                ("offer", _) => app.offer_remote(), ("open", _) => app.open_remote(), ("press", k) => app.remote_press(k), ("text", t) => app.remote_text(t), ("bring", _) => app.bring(),
                ("send", i) => app.send_device(i.parse().unwrap_or(0)),
                (_, n) => { let g = app.ui.global::<crate::Mando>(); log += &format!("{n}: paso {} «{}» {} pausa={} volumen={}\n", g.get_step(), g.get_title(), g.get_time(), g.get_paused(), g.get_volume()); }
            },
            // "market" abre los addons, "market texto" busca; "import fichero"; "limit" pasa al siguiente límite del perfil activo y "limit 5" deja cinco segundos.
            "market" => if arg.is_empty() { app.open_market() } else { app.search_market(arg) },
            "import" => if arg.is_empty() { app.open_import() } else { app.import_file(arg.into(), false) },
            "tweak" => app.tweak(arg),
            "limit" => { let p = app.st.borrow().profile; if arg.is_empty() { app.turn_limit(p) } else { app.leave_time(arg.parse().unwrap_or(0.0)) } }
            "subs" => log += &format!("{arg}: {:?} {} sid={} segundo={} velocidad={} retraso={} «{}» / «{}»\n", (app.sub_file(), app.syncing.get()), app.player.get("time-pos").unwrap_or_default(), app.player.get("sid").unwrap_or_default(), app.player.get("secondary-sid").unwrap_or_default(), app.player.get("sub-speed").unwrap_or_default(), app.player.get("sub-delay").unwrap_or_default(), app.player.get("sub-text").unwrap_or_default(), app.player.get("secondary-sub-text").unwrap_or_default()),
            // "choose English" elige los descargados en ese idioma.
            "choose" => { let i = app.st.borrow().playing.as_ref().and_then(|p| p.external.iter().position(|e| format!("{:?}", e.0) == arg)); app.choose_by_hand(&i.map_or(arg.into(), |i| format!("x{i}"))) }
            "second" => { app.st.borrow_mut().settings.subtitles2 = app.tracks().iter().filter_map(|t| t.lang).find(|l| format!("{l:?}") == arg).or(Some(lumbra_core::lang::Lang::Castellano)); app.choose_second() }
            "clock" => log += &format!("{arg}: {} pausa={} sala={}\n", app.player.get("time-pos").unwrap_or_default(), app.player.get("pause").unwrap_or_default(), app.in_room()),
            "language" => { app.st.borrow_mut().settings.language = arg.into(); app.apply_settings() }
            "restore" => app.restore_file(arg),
            "reset" => drop(report("")),
            "report" => log += &report(arg),
            "stats" => log += &stats(&app.player),
            "quit" => { let _ = std::fs::write(out.join("guion.txt"), &log); let _ = slint::quit_event_loop(); }
            _ => log += &format!("orden desconocida: {step}\n"),
        }
    });
    Some(timer)
}
