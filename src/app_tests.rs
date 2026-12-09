//! Pruebas de UI y de modelo: construyen la `App` real sin ventana y la manejan con
//! teclas, clics y arrastres (egui_kittest). Usan carpetas temporales para config, caché y autoguardado.
use super::*;
use egui::{Event, Key, Modifiers, PointerButton, pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use std::cell::{RefCell, RefMut};
use std::process::Command;
use std::rc::Rc;
use std::sync::{Mutex, MutexGuard, Once};

static LOCK: Mutex<()> = Mutex::new(());
static INIT: Once = Once::new();

fn root() -> PathBuf {
    std::env::temp_dir().join("sampler-qa")
}
fn fx(name: &str) -> PathBuf {
    root().join("fixtures").join(name)
}
fn ff(args: &[&str]) {
    let o = Command::new("ffmpeg").args(["-y", "-v", "error", "-nostdin"]).args(args).output().expect("ffmpeg");
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}
fn env_init() {
    INIT.call_once(|| {
        let r = root();
        let _ = std::fs::remove_dir_all(&r);
        std::fs::create_dir_all(r.join("fixtures/dir con espacios ñ")).unwrap();
        // SAFETY: se ejecuta una sola vez antes de crear ninguna App ni hilo de la app.
        unsafe {
            std::env::set_var("HOME", r.join("home"));
            std::env::set_var("XDG_CONFIG_HOME", r.join("cfg"));
            std::env::set_var("XDG_CACHE_HOME", r.join("cache"));
            std::env::set_var("XDG_DATA_HOME", r.join("data"));
            std::env::set_var("XDG_RUNTIME_DIR", r.join("run"));
        }
        std::fs::create_dir_all(r.join("home")).unwrap();
        std::fs::create_dir_all(r.join("run")).unwrap();
        let f = |n: &str| fx(n).to_string_lossy().to_string();
        ff(&["-f", "lavfi", "-i", "sine=f=440:d=4", "-ar", "44100", "-ac", "2", &f("sine4.wav")]);
        ff(&["-f", "lavfi", "-i", "sine=f=880:d=2", "-ac", "2", &f("short.mp3")]);
        ff(&["-f", "lavfi", "-i", "testsrc=s=320x240:r=25:d=3", "-pix_fmt", "yuv420p", &f("silent.mp4")]);
        ff(&["-f", "lavfi", "-i", "sine=f=300:d=3", "-c:a", "libopus", &f("audio.webm")]);
        ff(&["-f", "lavfi", "-i", "testsrc=s=320x240:r=25:d=4", "-f", "lavfi", "-i", "sine=f=500:d=4", "-shortest", "-pix_fmt", "yuv420p", &f("av4.mp4")]);
        ff(&["-f", "lavfi", "-i", "color=red:s=200x300", "-frames:v", "1", &f("img.png")]);
        std::fs::copy(fx("sine4.wav"), fx("dir con espacios ñ/música ñ prueba.wav")).unwrap();
    });
}

fn dur_of(p: &Path) -> f64 {
    let o = Command::new("ffprobe").args(["-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0"]).arg(p).output().unwrap();
    String::from_utf8_lossy(&o.stdout).trim().parse().unwrap_or_else(|_| panic!("ffprobe: {}", String::from_utf8_lossy(&o.stderr)))
}
fn peak(items: Vec<Item>, secs: f64) -> f32 {
    let p = root().join("peak.wav");
    audio::write_wav_range(&p, items, (secs * SR as f64) as usize, None).unwrap();
    let mut r = hound::WavReader::open(&p).unwrap();
    r.samples::<i16>().map(|s| (s.unwrap() as f32 / 32768.0).abs()).fold(0.0, f32::max)
}

struct T {
    h: Harness<'static>,
    app: Rc<RefCell<Option<App>>>,
    _g: MutexGuard<'static, ()>,
}
impl T {
    fn new() -> T {
        let g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        env_init();
        let r = root();
        for d in ["cfg", "cache/sampler/autosave", "home/Sampler"] {
            let _ = std::fs::remove_dir_all(r.join(d));
        }
        Self::build(g, |_| {})
    }
    fn build(g: MutexGuard<'static, ()>, pre: impl FnOnce(&mut App)) -> T {
        let app: Rc<RefCell<Option<App>>> = Rc::new(RefCell::new(None));
        let a2 = app.clone();
        let mut h = Harness::builder().with_size(egui::vec2(1360.0, 820.0)).build(move |ctx| {
            if let Some(a) = a2.borrow_mut().as_mut() {
                a.ui_frame(ctx);
            }
        });
        let mut a = App::with_ctx(h.ctx.clone());
        pre(&mut a);
        *app.borrow_mut() = Some(a);
        h.step();
        T { h, app, _g: g }
    }
    /// Reinicia la app (como cerrar y abrir el programa) conservando config, caché y autoguardado.
    fn restart(self) -> T {
        let T { h, app, _g } = self;
        drop(h);
        drop(app);
        Self::build(_g, |_| {})
    }
    fn a(&self) -> RefMut<'_, App> {
        RefMut::map(self.app.borrow_mut(), |o| o.as_mut().unwrap())
    }
    fn frames(&mut self, n: usize) {
        for _ in 0..n {
            self.h.step();
        }
    }
    fn key(&mut self, mods: Modifiers, key: Key) {
        self.h.input_mut().modifiers = mods;
        for pressed in [true, false] {
            self.h.input_mut().events.push(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: mods });
            self.h.step();
        }
        self.h.input_mut().modifiers = Modifiers::NONE;
        self.h.step();
    }
    fn k(&mut self, key: Key) {
        self.key(Modifiers::NONE, key);
    }
    fn ctrl(&mut self, key: Key) {
        self.key(Modifiers::COMMAND, key);
    }
    fn mv(&mut self, p: egui::Pos2) {
        self.h.input_mut().events.push(Event::PointerMoved(p));
        self.h.step();
    }
    fn btn(&mut self, p: egui::Pos2, pressed: bool, button: PointerButton) {
        self.h.input_mut().events.push(Event::PointerButton { pos: p, button, pressed, modifiers: Modifiers::NONE });
        self.h.step();
    }
    fn click_at(&mut self, p: egui::Pos2) {
        self.mv(p);
        self.btn(p, true, PointerButton::Primary);
        self.btn(p, false, PointerButton::Primary);
        self.frames(2);
    }
    fn drag(&mut self, from: egui::Pos2, to: egui::Pos2) {
        self.mv(from);
        self.btn(from, true, PointerButton::Primary);
        for i in 1..=6 {
            self.mv(from + (to - from) * (i as f32 / 6.0));
        }
        self.frames(1);
        self.btn(to, false, PointerButton::Primary);
        self.frames(3);
    }
    fn click_label(&mut self, label: &str) {
        self.h.get_by_label(label).click();
        self.frames(3);
    }
    /// Espera a que todos los assets estén decodificados.
    fn wait(&mut self) {
        for _ in 0..3000 {
            self.a().handle_messages();
            let done = {
                let a = self.a();
                a.st.assets.iter().all(|x| a.audio.contains_key(&x.id) || a.failed.contains_key(&x.id))
            };
            if done {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        self.frames(2);
    }
    fn start(&mut self) {
        self.a().start_new();
        self.frames(3);
    }
    fn import(&mut self, f: &str) -> u64 {
        let id = self.a().import_file(&fx(f), Kind::Meme, None).unwrap_or_else(|| panic!("no se importó {f}"));
        self.wait();
        id
    }
    /// Pone un clip del asset en el timeline (pista elegida o la que toque).
    fn put(&mut self, asset: u64, at: f64) -> u64 {
        self.a().add_to_timeline(asset, None, at);
        let id = self.a().sel_clip.unwrap();
        self.frames(2);
        id
    }
    fn clip(&self, id: u64) -> Clip {
        self.a().st.clip(id).cloned().unwrap_or_else(|| panic!("clip {id} no existe"))
    }
    fn toasts(&self) -> String {
        self.a().toasts.iter().map(|t| t.text.clone()).collect::<Vec<_>>().join(" | ")
    }
    /// Posición en pantalla del tiempo `t` (s) y la pista `i` (centro vertical).
    fn pt(&self, t: f64, track: usize) -> egui::Pos2 {
        let a = self.a();
        pos2(a.tl_geo.0 + t as f32 * 100.0 * a.zoom, a.tl_geo.1 + track as f32 * 68.0 + 34.0)
    }
}

// ---------------------------------------------------------------- pantalla de inicio

#[test]
fn welcome_card_starts_project() {
    let mut t = T::new();
    assert!(t.a().home);
    let c = t.h.ctx.screen_rect().center();
    t.click_at(pos2(c.x, c.y + 20.0));
    assert!(!t.a().home, "la tarjeta no abrió el proyecto");
    assert_eq!(t.a().st.tracks.len(), 3);
}

fn write_recovery(p: &Project) {
    let f = recovery_file();
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    let rec = Recovery { project: p.clone(), project_file: None, project_dir: None };
    std::fs::write(f, serde_json::to_string(&rec).unwrap()).unwrap();
}

#[test]
fn recovery_banner_recover_and_discard() {
    let t = T::new();
    let mut p = Project::new();
    p.clips.push(Clip { id: 50, asset: 9, name: "x".into(), track: p.tracks[0].id, start: 1.0, offset: 0.0, length: 2.0, fx: Fx::default(), muted: false });
    write_recovery(&p);
    let mut t = t.restart();
    assert!(t.a().recovery.is_some());
    assert!(recovery_file().exists(), "la copia se conserva hasta decidir");
    t.click_label("Recuperar");
    assert!(!t.a().home);
    assert_eq!(t.a().st.clips.len(), 1);
    assert!(t.a().recovery.is_none());
    // descartar
    write_recovery(&p);
    let mut t = t.restart();
    assert!(t.a().recovery.is_some());
    t.click_label("Descartar");
    assert!(t.a().recovery.is_none() && t.a().home);
    assert!(!recovery_file().exists());
    // corrupta: se ignora sin romper
    std::fs::write(recovery_file(), "{no es json").unwrap();
    let t = t.restart();
    assert!(t.a().recovery.is_none());
}

#[test]
fn recents_list_and_open() {
    let mut t = T::new();
    t.start();
    let id = t.import("sine4.wav");
    t.put(id, 0.0);
    let f = root().join("proj-recientes/mi proyecto ñ.json");
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    t.a().save_to(f.clone());
    assert!(f.exists());
    assert_eq!(t.a().recents().len(), 1);
    let mut t = t.restart();
    assert!(t.a().home);
    assert_eq!(t.a().recents().len(), 1);
    t.h.get_by_label_contains("mi proyecto ñ").click();
    t.frames(3);
    assert!(!t.a().home, "clic en reciente no abrió: {}", t.toasts());
    assert_eq!(t.a().st.clips.len(), 1);
}

// ---------------------------------------------------------------- modo audio

#[test]
fn audio_import_detect_and_paths() {
    let mut t = T::new();
    t.start();
    let w = t.import("sine4.wav");
    let m = t.import("short.mp3");
    let sp = t.a().import_file(&fx("dir con espacios ñ/música ñ prueba.wav"), Kind::Voice, None).unwrap();
    t.wait();
    assert!((t.a().audio[&w].duration() - 4.0).abs() < 0.05);
    let md = t.a().audio[&m].duration();
    assert!((md - 2.0).abs() < 0.2, "mp3 dur {md}");
    assert!(t.a().audio.contains_key(&sp));
    assert_eq!(t.a().st.asset(sp).unwrap().name, "música ñ prueba");
    assert!(t.a().asset_path(sp).unwrap().exists());
    // imágenes no valen en audio
    assert!(t.a().import_file(&fx("img.png"), Kind::Meme, None).is_none());
    assert!(t.toasts().contains("solo trabaja con audio"));
    // el mismo archivo dos veces no pisa la copia
    let w2 = t.import("sine4.wav");
    let p1 = t.a().asset_path(w);
    let p2 = t.a().asset_path(w2);
    assert_ne!(p1, p2);
    // archivo inexistente / basura: toast y nada colgado
    assert!(t.a().import_file(&root().join("no-existe.wav"), Kind::Meme, None).is_none());
    std::fs::write(root().join("basura.wav"), b"esto no es audio").unwrap();
    let b = t.a().import_file(&root().join("basura.wav"), Kind::Meme, None).unwrap();
    t.wait();
    assert!(t.a().failed.contains_key(&b), "basura debe marcarse como fallida");
    t.a().add_to_timeline(b, None, 0.0);
    assert!(t.a().st.clips.is_empty(), "no se debe poner en el timeline un audio fallido");
    t.frames(3); // la biblioteca dibuja la fila fallida sin romper
}

#[test]
fn audio_lib_drag_move_trim_snap() {
    let mut t = T::new();
    t.start();
    let id = t.import("sine4.wav");
    t.frames(3);
    // arrastrar de la biblioteca a la pista 1 en t=2
    let bb = t.h.get_by_label("sine4").bounding_box().unwrap();
    let from = pos2(((bb.x0 + bb.x1) / 2.0) as f32, ((bb.y0 + bb.y1) / 2.0) as f32);
    let to = t.pt(2.0, 0);
    t.drag(from, to);
    assert_eq!(t.a().st.clips.len(), 1, "el arrastre desde la biblioteca no creó el clip: {}", t.toasts());
    let c = t.a().st.clips[0].clone();
    assert!((c.start - 2.0).abs() < 0.03 && (c.length - 4.0).abs() < 0.05, "{c:?}");
    assert_eq!(c.asset, id);
    assert_eq!(c.track, t.a().st.tracks[0].id);
    // mover sin imán (N)
    t.k(Key::N);
    assert!(!t.a().cfg.snap);
    t.drag(t.pt(4.0, 0), t.pt(4.0, 0) + egui::vec2(150.0, 0.0));
    let s = t.clip(c.id).start;
    assert!((s - 3.5).abs() < 0.03, "mover libre: {s}");
    // mover a otra pista
    t.drag(t.pt(5.5, 0), t.pt(5.5, 2));
    assert_eq!(t.clip(c.id).track, t.a().st.tracks[2].id);
    t.drag(t.pt(5.5, 2), t.pt(5.5, 0));
    // segundo clip en otra pista, que empieza en 10; con imán el final del primero (≈7.5+) salta a 10
    t.a().st.clips[0].start = 3.0;
    let c2 = t.put(id, 10.0);
    let tr1 = t.a().st.tracks[1].id;
    t.a().st.clips.iter_mut().find(|x| x.id == c2).unwrap().track = tr1;
    t.frames(2);
    t.a().st.clips[0].start = 3.0; // termina en 7
    t.frames(2);
    t.drag(t.pt(5.0, 0), t.pt(5.0, 0) + egui::vec2(296.0, 0.0)); // +2.96 → fin 9.96: sin imán 5.96
    let s = t.clip(c.id).start;
    assert!((s - 5.96).abs() < 0.03, "sin imán debe quedar libre: {s}");
    t.k(Key::N);
    assert!(t.a().cfg.snap);
    t.a().st.clips[0].start = 3.0;
    t.frames(2);
    t.drag(t.pt(5.0, 0), t.pt(5.0, 0) + egui::vec2(296.0, 0.0));
    let s = t.clip(c.id).start;
    assert!((s - 6.0).abs() < 1e-6, "con imán el final debe pegarse a 10: start {s}");
    // recortar por la derecha y por la izquierda (imán apagado para medir exacto)
    t.k(Key::N);
    t.a().st.clip_mut(c.id).unwrap().start = 1.0;
    t.frames(2);
    let c = t.clip(c.id);
    let (x_end, x_start) = (t.pt(c.end(), 0).x, t.pt(c.start, 0).x);
    let y = t.pt(0.0, 0).y;
    t.drag(pos2(x_end - 4.0, y), pos2(x_end - 104.0, y));
    let n = t.clip(c.id);
    assert!((n.length - (c.length - 1.0)).abs() < 0.03, "trim derecho {n:?}");
    t.drag(pos2(x_start + 4.0, y), pos2(x_start + 54.0, y));
    let n2 = t.clip(c.id);
    assert!((n2.start - (n.start + 0.5)).abs() < 0.03 && (n2.offset - 0.5).abs() < 0.03 && (n2.length - (n.length - 0.5)).abs() < 0.03, "trim izquierdo {n2:?}");
    // undo devuelve el recorte
    t.ctrl(Key::Z);
    assert!((t.clip(c.id).start - n.start).abs() < 0.03, "undo del trim izquierdo");
}

#[test]
fn audio_edit_shortcuts() {
    let mut t = T::new();
    t.start();
    let id = t.import("sine4.wav");
    let c1 = t.put(id, 1.0);
    // dividir con S
    t.a().playhead = 3.0;
    t.k(Key::S);
    assert_eq!(t.a().st.clips.len(), 2);
    let l = t.clip(c1);
    let r = t.a().st.clips[1].clone();
    assert!((l.length - 2.0).abs() < 1e-9 && (r.start - 3.0).abs() < 1e-9 && (r.offset - 2.0).abs() < 1e-9 && (r.length - 2.0).abs() < 1e-9, "{l:?} {r:?}");
    assert_eq!(t.a().sel_clip, Some(r.id));
    // dividir fuera del clip no hace nada
    t.a().playhead = 20.0;
    t.k(Key::S);
    assert_eq!(t.a().st.clips.len(), 2);
    // Ctrl+A, Ctrl+D (duplicar), copiar/pegar
    t.ctrl(Key::A);
    assert_eq!(t.a().sel.len(), 2);
    t.ctrl(Key::D);
    assert_eq!(t.a().st.clips.len(), 4);
    t.k(Key::Delete);
    assert_eq!(t.a().st.clips.len(), 2);
    t.ctrl(Key::Z);
    assert_eq!(t.a().st.clips.len(), 4, "undo de borrar");
    t.ctrl(Key::Y);
    assert_eq!(t.a().st.clips.len(), 2, "redo");
    t.ctrl(Key::A);
    t.a().copy_clip();
    t.a().playhead = 10.0;
    t.a().paste_clip();
    assert_eq!(t.a().st.clips.len(), 4);
    let starts: Vec<f64> = t.a().st.clips.iter().map(|c| c.start).collect();
    assert!((starts[2] - 10.0).abs() < 1e-9 && (starts[3] - 12.0).abs() < 1e-9, "{starts:?}");
    // unir (Ctrl+J) los dos pegados
    {
        let mut a = t.a();
        a.sel = a.st.clips[2..].iter().map(|c| c.id).collect();
        a.sel_clip = a.sel.iter().next().copied();
    }
    t.ctrl(Key::J);
    t.wait();
    assert_eq!(t.a().st.clips.len(), 3, "{}", t.toasts());
    let j = t.a().st.clips.last().unwrap().clone();
    assert!((j.length - 4.0).abs() < 0.05, "unido {j:?}");
    // borrado con ondulación (Shift+Del)
    t.a().st.clips.retain(|c| c.id == c1 || c.start > 2.9);
    t.a().sel_clip = Some(c1);
    t.a().sel = [c1].into();
    let tr = t.clip(c1).track;
    let after: Vec<(u64, f64)> = t.a().st.clips.iter().filter(|c| c.id != c1 && c.track == tr).map(|c| (c.id, c.start)).collect();
    t.key(Modifiers::SHIFT, Key::Delete);
    for (id, s0) in after {
        assert!((t.clip(id).start - (s0 - 2.0)).abs() < 1e-6, "ripple: clip {id} {s0} → {}", t.clip(id).start);
    }
    assert!(t.a().st.clip(c1).is_none());
    // Escape deselecciona
    t.a().select_all();
    t.k(Key::Escape);
    assert!(t.a().sel.is_empty());
}

#[test]
fn audio_region_and_exports() {
    let mut t = T::new();
    t.start();
    let id = t.import("sine4.wav");
    t.put(id, 0.0);
    t.a().playhead = 1.0;
    t.k(Key::I);
    assert_eq!(t.a().st.region.map(|r| r.0), Some(1.0));
    t.a().playhead = 3.0;
    t.k(Key::O);
    assert_eq!(t.a().st.region, Some((1.0, 3.0)));
    let wav = root().join("out/región ñ.wav");
    std::fs::create_dir_all(wav.parent().unwrap()).unwrap();
    let r = t.a().st.region;
    t.a().export_to(wav.clone(), r);
    assert!((dur_of(&wav) - 2.0).abs() < 0.01, "región {}", dur_of(&wav));
    let full = root().join("out/todo.wav");
    t.a().export_to(full.clone(), None);
    assert!((dur_of(&full) - 4.0).abs() < 0.01);
    let mp3 = root().join("out/todo.mp3");
    t.a().export_to(mp3.clone(), r);
    assert!((dur_of(&mp3) - 2.0).abs() < 0.1, "mp3 {}", dur_of(&mp3));
    // Alt+X quita la región
    t.key(Modifiers::ALT, Key::X);
    assert!(t.a().st.region.is_none(), "Alt+X no quitó la región");
    // I después de O no deja región invertida
    t.a().playhead = 3.5;
    t.k(Key::I);
    let (a, b) = t.a().st.region.unwrap();
    assert!(a < b, "región invertida {a} {b}");
    // O al inicio no hace nada
    t.a().playhead = 0.0;
    t.a().st.region = None;
    t.k(Key::O);
    assert!(t.a().st.region.is_none());
}

#[test]
fn audio_mix_mute_solo_gain() {
    let mut t = T::new();
    t.start();
    let id = t.import("sine4.wav");
    let a = t.put(id, 0.0);
    let tr1 = t.a().st.tracks[1].id;
    let b = t.put(id, 0.0);
    t.a().st.clip_mut(b).unwrap().track = tr1;
    let p_both = peak(t.a().timeline_items(), 1.0);
    assert!(p_both > 0.0);
    assert_eq!(t.a().timeline_items().len(), 2);
    // pista silenciada
    t.a().st.tracks[1].muted = true;
    assert_eq!(t.a().timeline_items().len(), 1);
    t.a().st.tracks[1].muted = false;
    // solo
    t.a().st.tracks[1].solo = true;
    assert_eq!(t.a().timeline_items().len(), 1);
    t.a().st.tracks[1].solo = false;
    // M silencia el clip seleccionado
    t.a().select_only(a);
    t.k(Key::M);
    assert!(t.clip(a).muted);
    assert_eq!(t.a().timeline_items().len(), 1);
    t.k(Key::M);
    assert!(!t.clip(a).muted);
    // ganancia de pista: mitad
    t.a().st.clips.retain(|c| c.id == a);
    let p1 = peak(t.a().timeline_items(), 1.0);
    let tid = t.a().st.tracks[0].id;
    t.a().st.tracks.iter_mut().find(|x| x.id == tid).unwrap().gain = 0.5;
    let p2 = peak(t.a().timeline_items(), 1.0);
    assert!((p2 / p1 - 0.5).abs() < 0.02, "ganancia de pista {p1} → {p2}");
    // volumen del clip a 0 = silencio; fades; reverb añade cola
    t.a().st.clip_mut(a).unwrap().fx.volume = 0.0;
    assert!(peak(t.a().timeline_items(), 1.0) < 1e-4);
    t.a().st.clip_mut(a).unwrap().fx = Fx { fade_in: 1.0, ..Fx::default() };
    let w = root().join("fade.wav");
    audio::write_wav_range(&w, t.a().timeline_items(), 0, None).unwrap();
    let mut rd = hound::WavReader::open(&w).unwrap();
    let first: Vec<i16> = rd.samples::<i16>().take(2000).map(|x| x.unwrap()).collect();
    assert!(first.iter().map(|x| x.abs()).max().unwrap() < 800, "el fade in debe empezar en silencio");
    t.a().st.clip_mut(a).unwrap().fx = Fx { reverb: 0.8, ..Fx::default() };
    let n = audio::write_wav_range(&w, t.a().timeline_items(), 0, None).unwrap();
    assert!(n > 4 * SR as usize + 10_000, "la reverb debe alargar la mezcla: {n}");
    // pitch +12 → el doble de rápido: el clip de 4 s sin cambiar su largo suena solo 2 s de fuente restante
    t.a().st.clip_mut(a).unwrap().fx = Fx { pitch: 12.0, ..Fx::default() };
    let n = audio::write_wav_range(&w, t.a().timeline_items(), 0, None).unwrap();
    assert!((n as f64 / SR as f64 - 2.0).abs() < 0.05, "pitch +12 sin ajustar el largo: {n} frames");
}

#[test]
fn audio_tempo_stretch_math() {
    let mut t = T::new();
    t.start();
    let id = t.import("sine4.wav");
    let c = t.put(id, 0.0);
    {
        let mut a = t.a();
        let cm = a.st.clip_mut(c).unwrap();
        cm.fx.tempo = 0.5; // más lento: dura el doble
        cm.offset = 1.0;
        cm.length = 3.0;
    }
    let items = t.a().export_items(None);
    assert_eq!(items.len(), 1);
    assert!(t.a().stretch.contains_key(&(id, 500)), "no se generó la versión estirada");
    let d = t.a().stretch[&(id, 500)].duration();
    assert!((d - 8.0).abs() < 0.15, "4 s a ×0.5 deben durar ~8 s, dura {d}");
    // offset 1.0 s de la fuente = 2.0 s del estirado; 3 s de largo caben (8-2=6)
    let w = root().join("tempo.wav");
    let n = audio::write_wav_range(&w, items, 0, None).unwrap();
    assert!((n as f64 / SR as f64 - 3.0).abs() < 0.05, "largo exportado {n}");
    // misma cuenta sin versión estirada (reproducción mientras se genera): ratio simple
    t.a().stretch.clear();
    let items = t.a().timeline_items();
    let n = audio::write_wav_range(&w, items, 0, None).unwrap();
    assert!((n as f64 / SR as f64 - 3.0).abs() < 0.05, "sin caché {n}");
    // dividir un clip con tempo: la fuente avanza a ratio
    t.a().stretch.clear();
    t.a().playhead = 1.0;
    t.a().select_only(c);
    t.a().split_clip();
    let r = t.a().st.clips[1].clone();
    assert!((r.offset - (1.0 + 1.0 * 0.5)).abs() < 1e-9, "offset del lado derecho {}", r.offset);
    assert!((r.length - 2.0).abs() < 1e-9);
}

#[test]
fn audio_tempo_speedup_clamps_length() {
    // acelerar un clip que ya llega al final de la fuente: el largo no debe pasarse de lo que hay
    let mut t = T::new();
    t.start();
    let id = t.import("sine4.wav");
    let c = t.put(id, 0.0);
    assert!((t.clip(c).length - 4.0).abs() < 0.05);
    t.a().select_only(c);
    t.a().st.clip_mut(c).unwrap().fx.tempo = 2.0;
    t.frames(3);
    let l = t.clip(c).length;
    assert!(l <= 2.05, "con ×2 el clip no puede durar más de 2 s (hay 4 s de fuente): {l}");
}

#[test]
fn audio_save_load_roundtrip_and_autosave() {
    let mut t = T::new();
    t.start();
    let id = t.import("sine4.wav");
    let c = t.put(id, 1.5);
    t.a().st.clip_mut(c).unwrap().fx = Fx { volume: 1.3, pitch: 2.0, reverb: 0.2, fade_in: 0.3, fade_out: 0.4, tempo: 1.25 };
    t.a().st.clip_mut(c).unwrap().length = 2.0;
    t.a().st.region = Some((0.5, 2.0));
    t.a().st.tracks[1].gain = 0.7;
    t.a().st.tracks[1].solo = true;
    let before = t.a().st.clone();
    let f = root().join("save/proyecto ñ y espacios.json");
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    // los assets viven en la carpeta del proyecto previo: se copian al guardar en otra
    t.a().save_to(f.clone());
    assert!(f.exists());
    assert!(f.parent().unwrap().join("audio/sine4.wav").exists() || t.a().asset_path(id).unwrap().exists());
    let mut t2 = t.restart();
    t2.a().load_project(&f);
    t2.wait();
    assert_eq!(t2.a().st, before);
    assert!(t2.a().audio.contains_key(&id));
    assert!(!t2.a().home);
    // autosave: tras 60 s con cambios escribe recovery.json
    t2.a().autosave_at = Instant::now() - Duration::from_secs(61);
    t2.a().st.clip_mut(c).unwrap().start = 3.0;
    t2.frames(2);
    let rec: Recovery = serde_json::from_str(&std::fs::read_to_string(recovery_file()).expect("no hay recovery.json")).unwrap();
    assert_eq!(rec.project.clip(c).unwrap().start, 3.0);
    // guardar de verdad borra la copia
    t2.ctrl(Key::S);
    assert!(!recovery_file().exists(), "Ctrl+S debe borrar la recuperación");
}

#[test]
fn audio_live_updates_while_playing() {
    let mut t = T::new();
    t.start();
    let id = t.import("sine4.wav");
    let c = t.put(id, 0.0);
    t.a().playhead = 0.5;
    t.k(Key::Space);
    if !t.a().player.is(PlayMode::Timeline) {
        eprintln!("SKIP live: sin salida de audio ({:?})", t.a().player.error);
        return;
    }
    {
        let a = t.a();
        assert_eq!(a.live.as_ref(), Some(&a.st));
    }
    for step in 0..4 {
        std::thread::sleep(Duration::from_millis(60));
        {
            let mut a = t.a();
            match step {
                0 => a.st.clip_mut(c).unwrap().fx.volume = 0.3,
                1 => a.st.tracks[0].muted = true,
                2 => {
                    a.st.tracks[0].muted = false;
                    a.st.clip_mut(c).unwrap().start = 0.7;
                }
                _ => a.st.clip_mut(c).unwrap().fx.reverb = 0.5,
            }
        }
        t.frames(2);
        let a = t.a();
        assert!(a.player.is(PlayMode::Timeline), "el cambio {step} cortó la reproducción");
        assert_eq!(a.live.as_ref(), Some(&a.st), "el cambio {step} no llegó al mezclador");
    }
    // un asset que termina de cargar mientras suena también se incorpora
    t.k(Key::Space);
    assert!(!t.a().player.is(PlayMode::Timeline));
}

// ---------------------------------------------------------------- casos límite

fn all_keys(t: &mut T) {
    let plain = [Key::S, Key::Delete, Key::Backspace, Key::M, Key::I, Key::O, Key::N, Key::Escape, Key::Home, Key::End, Key::Comma, Key::Period, Key::ArrowLeft, Key::ArrowRight, Key::Space];
    for k in plain {
        t.k(k);
        if t.a().player.is(PlayMode::Timeline) {
            t.k(Key::Space);
        }
    }
    for k in [Key::Z, Key::Y, Key::A, Key::C, Key::X, Key::V, Key::J, Key::D] {
        t.ctrl(k);
    }
    t.key(Modifiers::SHIFT, Key::Delete);
    t.key(Modifiers::ALT, Key::X);
}

#[test]
fn edge_empty_projects_never_panic() {
    let mut t = T::new();
    t.start();
    all_keys(&mut t);
    t.a().export();
    t.a().export_region();
    t.a().join_clips();
    t.a().open_separation(None);
    t.a().open_trim(999);
    t.a().play_asset(999);
    t.a().delete_asset(999);
    t.a().add_to_timeline(999, None, 0.0);
    t.frames(3);
}

#[test]
fn edge_degenerate_clips() {
    let mut t = T::new();
    t.start();
    let id = t.import("sine4.wav");
    let c = t.put(id, 0.0);
    for (start, len) in [(0.0, 0.0), (0.0, 1e-9), (-5.0, 2.0), (1e6, 1.0), (0.0, 0.05), (2.0, -1.0)] {
        {
            let mut a = t.a();
            let cm = a.st.clip_mut(c).unwrap();
            cm.start = start;
            cm.length = len;
            a.select_only(c);
            a.playhead = start + len / 2.0;
        }
        t.frames(2);
        t.k(Key::S);
        t.ctrl(Key::D);
        t.ctrl(Key::J);
        let n = t.a().st.clips.len();
        t.a().st.clips.truncate(1);
        if start < 100.0 {
            let items = t.a().export_items(None);
            let w = root().join("deg.wav");
            audio::write_wav_range(&w, items, 0, None).unwrap();
        }
        let items = t.a().timeline_items();
        assert!(items.len() <= 1);
        let _ = n;
        t.a().select_only(c);
        t.key(Modifiers::SHIFT, Key::Delete);
        // reponer el clip
        if t.a().st.clip(c).is_none() {
            let cl = Clip { id: c, asset: id, name: "r".into(), track: t.a().st.tracks[0].id, start: 0.0, offset: 0.0, length: 1.0, fx: Fx::default(), muted: false };
            t.a().st.clips.push(cl);
        }
    }
    // arrastres sobre un clip diminuto
    t.a().st.clip_mut(c).unwrap().start = 3.0;
    t.a().st.clip_mut(c).unwrap().length = 0.05;
    t.frames(2);
    t.drag(t.pt(3.02, 0), t.pt(3.02, 0) + egui::vec2(-300.0, 0.0));
    assert!(t.clip(c).start >= 0.0, "posición negativa tras arrastrar: {}", t.clip(c).start);
    // región degenerada cargada de un archivo
    t.a().st.region = Some((3.0, 1.0));
    t.frames(2);
    let w = root().join("deg-region.wav");
    t.a().export_to(w, Some((3.0, 1.0)));
    t.a().st.region = Some((f64::NAN, 2.0));
    t.frames(2);
    // nudge por debajo de 0
    t.a().select_only(c);
    t.a().st.clip_mut(c).unwrap().start = 0.0;
    t.a().nudge(-1.0);
    assert_eq!(t.clip(c).start, 0.0);
    // ripple con clips sin hueco ni pista
    t.a().st.tracks.clear();
    t.frames(2);
    t.a().paste_clip();
    t.a().add_to_timeline(id, None, 0.0);
    assert!(!t.a().st.tracks.is_empty());
}

#[test]
fn edge_load_corrupt_old_missing() {
    let mut t = T::new();
    let d = root().join("cargas ñ");
    std::fs::create_dir_all(d.join("audio")).unwrap();
    // corrupto
    std::fs::write(d.join("malo.json"), "{\"version\": 1, \"clips\": [ {").unwrap();
    t.a().load_project(&d.join("malo.json"));
    assert!(t.toasts().contains("No se pudo abrir"), "{}", t.toasts());
    assert!(t.a().home, "un proyecto corrupto no debe sacar de la pantalla de inicio");
    // vacío y que no existe
    std::fs::write(d.join("vacio.json"), "").unwrap();
    t.a().load_project(&d.join("vacio.json"));
    t.a().load_project(&d.join("no-existe.json"));
    assert!(t.a().home);
    // formato viejo, incluso de un proyecto de video de versiones anteriores:
    // se abre igual, sin región/gain/tempo, y los títulos (sin audio) se descartan
    std::fs::copy(fx("av4.mp4"), d.join("audio/viejo.mp4")).unwrap();
    let old = r#"{"version":1,"next_id":20,"mode":"Video","canvas":[1080,1920],
"assets":[{"id":1,"name":"viejo","file":"audio/viejo.mp4","kind":"Meme","media":"Video"}],
"tracks":[{"id":3,"name":"Video 1","video":true},{"id":4,"name":"Audio 1"}],
"clips":[{"id":12,"asset":1,"name":"viejo","track":3,"start":0.0,"offset":1.0,"length":2.0},{"id":11,"asset":0,"name":"Texto","track":3,"start":2.0,"offset":0.0,"length":3.0,"text":{"text":"hola"}}]}"#;
    std::fs::write(d.join("viejo.json"), old).unwrap();
    t.a().load_project(&d.join("viejo.json"));
    t.wait();
    assert!(!t.a().home, "{}", t.toasts());
    assert_eq!(t.a().st.tracks.len(), 2);
    assert_eq!(t.a().st.tracks[0].gain, 1.0);
    assert_eq!(t.a().st.clips.len(), 1, "el título sin audio debe descartarse");
    let p = root().join("out/viejo.wav");
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    t.a().export_to(p.clone(), None);
    assert!((dur_of(&p) - 2.0).abs() < 0.1, "{}", dur_of(&p));
    // asset faltante: carga, avisa y no se cuelga
    std::fs::remove_file(d.join("audio/viejo.mp4")).unwrap();
    let mut t = t.restart();
    t.a().load_project(&d.join("viejo.json"));
    t.wait();
    t.a().playhead = 0.5;
    t.frames(5);
    assert!(t.toasts().contains("No se pudo decodificar"), "{}", t.toasts());
    assert!(t.a().failed.contains_key(&1));
    // con el asset roto: se puede dividir, borrar y exportar
    t.a().select_only(12);
    t.a().playhead = 1.0;
    t.k(Key::S);
    t.a().export_to(root().join("out/roto.wav"), None);
    // referencias colgantes: clip con pista inexistente y asset inexistente
    let mut pr = t.a().st.clone();
    pr.clips.push(Clip { id: 90, asset: 77, name: "fantasma".into(), track: 555, start: 0.0, offset: 0.0, length: 1.0, fx: Fx::default(), muted: false });
    std::fs::write(d.join("fantasma.json"), serde_json::to_string(&pr).unwrap()).unwrap();
    t.a().load_project(&d.join("fantasma.json"));
    t.frames(5);
    t.a().playhead = 0.5;
    t.k(Key::Space);
    t.frames(3);
    let _ = t.a().timeline_items();
    // sin pistas en el archivo
    let mut pr = Project::new();
    pr.tracks.clear();
    std::fs::write(d.join("sinpistas.json"), serde_json::to_string(&pr).unwrap()).unwrap();
    t.a().load_project(&d.join("sinpistas.json"));
    t.frames(5);
    t.a().add_to_timeline(1, None, 0.0);
    t.frames(3);
    assert!(!t.a().st.tracks.is_empty(), "debe crearse una pista");
}

// ---------------------------------------------------------------- ventanas y entradas de la interfaz

#[test]
fn ui_tiny_clip_left_edge_drag_does_not_panic() {
    let mut t = T::new();
    t.start();
    let id = t.import("sine4.wav");
    let c = t.put(id, 2.0);
    t.a().zoom = 8.0;
    t.a().playhead = 2.02;
    t.a().select_only(c);
    t.k(Key::S); // el trozo derecho dura 3.98; el izquierdo 0.02
    t.a().zoom = 8.0;
    t.frames(2);
    let left = t.a().st.clips.iter().find(|x| x.id == c).cloned().unwrap();
    assert!(left.length < 0.05);
    let y = t.pt(0.0, 0).y;
    let x = t.pt(left.start, 0).x;
    t.drag(pos2(x + 3.0, y), pos2(x + 40.0, y));
    t.drag(pos2(x + 3.0, y), pos2(x - 40.0, y));
    let l2 = t.clip(c);
    assert!(l2.length > 0.0 && l2.start >= 0.0);
    // y por la derecha
    let xe = t.pt(l2.end(), 0).x;
    t.drag(pos2(xe - 1.0, y), pos2(xe + 60.0, y));
}

#[test]
fn ui_windows_and_dialogs_open_without_panics() {
    let mut t = T::new();
    t.start();
    let av = t.import("av4.mp4");
    let aud = t.import("short.mp3");
    let c = t.put(av, 0.0);
    // ventanas auxiliares
    t.a().open_trim(aud);
    t.frames(3);
    t.a().trim = None;
    t.a().play_asset(aud);
    t.frames(3);
    t.a().mini = None;
    t.a().player.stop();
    t.a().open_separation(Some(SepSrc::Asset(aud)));
    t.frames(3);
    t.a().sep = None;
    t.a().select_only(c);
    t.a().open_separation(None);
    t.frames(3);
    t.a().sep = None;
    t.a().show_link = true;
    t.a().show_help = true;
    t.a().show_about = true;
    t.frames(4);
    t.a().show_link = false;
    t.a().show_help = false;
    t.a().show_about = false;
    // renombrar y borrar assets de la biblioteca (el clip que lo usa desaparece o queda sin romper)
    t.a().delete_asset(av);
    t.frames(3);
    assert!(t.a().st.asset(av).is_some() && t.toasts().contains("se usa en el timeline"), "no debe borrar un asset en uso");
    t.a().st.clips.retain(|x| x.asset != av);
    t.a().delete_asset(av);
    assert!(t.a().st.asset(av).is_none());
    // una imagen no se importa
    assert!(t.a().import_file(&fx("img.png"), Kind::Meme, None).is_none());
    assert!(t.toasts().contains("solo trabaja con audio"), "{}", t.toasts());
    // menú de ayuda
    t.click_label("Ayuda");
    t.frames(2);
}

#[test]
fn ui_dropped_files_import_and_home_ignores() {
    let mut t = T::new();
    t.start();
    t.h.input_mut().dropped_files.push(egui::DroppedFile { path: Some(fx("short.mp3")), ..Default::default() });
    t.frames(2);
    t.wait();
    assert_eq!(t.a().st.assets.len(), 1);
    // dropped en la pantalla de inicio: no debe romper (y debe importarse al abrir proyecto o ignorarse)
    t.a().home = true;
    t.h.input_mut().dropped_files.push(egui::DroppedFile { path: Some(fx("short.mp3")), ..Default::default() });
    t.frames(2);
}

#[test]
fn ui_new_project_menu_resets() {
    let mut t = T::new();
    t.start();
    let id = t.import("sine4.wav");
    t.put(id, 0.0);
    t.click_label("Archivo");
    t.h.get_by_label_contains("Nuevo proyecto").click();
    t.frames(3);
    assert!(t.a().home);
    let c = t.h.ctx.screen_rect().center();
    t.click_at(pos2(c.x, c.y + 20.0));
    assert!(!t.a().home);
    assert!(t.a().st.clips.is_empty() && t.a().st.assets.is_empty(), "el proyecto nuevo arrastra datos del anterior");
    assert!(t.a().audio.is_empty());
}

#[test]
fn audio_ruler_click_while_playing_seeks() {
    let mut t = T::new();
    t.start();
    let id = t.import("sine4.wav");
    t.put(id, 0.0);
    t.a().playhead = 0.2;
    t.k(Key::Space);
    if !t.a().player.is(PlayMode::Timeline) {
        return;
    }
    let p = pos2(t.pt(3.0, 0).x, t.a().tl_geo.1 - 15.0);
    t.click_at(p);
    assert!(t.a().playhead > 2.9, "el clic en la regla no movió el cabezal: {}", t.a().playhead);
    assert!(t.a().player.is(PlayMode::Timeline), "siguió sonando desde la nueva posición");
    t.k(Key::Space);
}

// ---------------------------------------------------------------- MCP (control remoto)

fn mc(t: &T, tool: &str, args: serde_json::Value) -> Result<serde_json::Value, String> {
    t.a().mcp_call(tool, &args)
}
fn p(f: &str) -> String {
    fx(f).to_string_lossy().to_string()
}

#[test]
fn mcp_errors_never_panic() {
    use serde_json::json;
    let mut t = T::new();
    assert!(mc(&t, "no_existe", json!({})).unwrap_err().contains("desconocida"));
    assert!(mc(&t, "get_state", json!([1])).is_err());
    mc(&t, "new_project", json!({})).unwrap();
    for (tool, args) in [
        ("add_clip", json!({"asset": "x"})),
        ("add_clip", json!({"asset": 999})),
        ("move_clip", json!({"id": 1})),
        ("move_clip", json!({"id": 424242, "start": 1})),
        ("trim_clip", json!({"id": 424242, "start": 1})),
        ("split_clip", json!({"id": -3})),
        ("delete_clip", json!({"id": null})),
        ("set_fx", json!({"id": 1, "volume": "alto"})),
        ("set_track", json!({"id": 999})),
        ("set_region", json!({"in": 5, "out": 1})),
        ("set_region", json!({"in": 1})),
        ("set_playhead", json!({"t": -1})),
        ("undo", json!({})),
        ("redo", json!({})),
        ("open_project", json!({"path": "/no/existe.json"})),
        ("import_file", json!({"path": "/no/existe.wav"})),
        ("export_audio", json!({"path": "/tmp/x.wav"})),
    ] {
        assert!(mc(&t, tool, args.clone()).is_err(), "{tool} {args} debía fallar");
    }
    t.frames(2);
}

#[test]
fn mcp_audio_edit_flow_and_state_roundtrip() {
    use serde_json::json;
    let mut t = T::new();
    mc(&t, "new_project", json!({})).unwrap();
    t.frames(2);
    let asset = mc(&t, "import_file", json!({"path": p("sine4.wav"), "kind": "voice"})).unwrap()["asset"].as_u64().unwrap();
    t.wait();
    let st = mc(&t, "get_state", json!({})).unwrap();
    assert_eq!(st["assets_ready"][asset.to_string()], true);

    let a = mc(&t, "add_clip", json!({"asset": asset, "start": 0.0})).unwrap()["id"].as_u64().unwrap();
    let b = mc(&t, "add_clip", json!({"asset": asset, "start": 5.0})).unwrap()["id"].as_u64().unwrap();
    t.frames(2);
    assert_eq!(t.clip(a).track, t.clip(b).track);
    // recorte: 1..3 s del timeline => offset 1, largo 2
    mc(&t, "trim_clip", json!({"id": a, "start": 1.0, "end": 3.0})).unwrap();
    let c = t.clip(a);
    assert!((c.start - 1.0).abs() < 1e-9 && (c.offset - 1.0).abs() < 1e-9 && (c.length - 2.0).abs() < 1e-9);
    assert!(mc(&t, "trim_clip", json!({"id": a, "start": 3.0, "end": 2.0})).is_err());
    // dividir
    assert!(mc(&t, "split_clip", json!({"id": a, "at": 9.0})).is_err());
    let sp = mc(&t, "split_clip", json!({"id": a, "at": 2.0})).unwrap();
    let right = sp["right"].as_u64().unwrap();
    assert!((t.clip(a).length - 1.0).abs() < 1e-9 && (t.clip(right).start - 2.0).abs() < 1e-9);
    // fx con límites
    let fxv = mc(&t, "set_fx", json!({"id": b, "volume": 5, "pitch": 3, "fade_in": 0.5})).unwrap();
    assert_eq!(fxv["volume"], 2.0);
    assert_eq!(t.clip(b).fx.pitch, 3.0);
    // pista
    let tr = t.clip(b).track;
    mc(&t, "set_track", json!({"id": tr, "gain": 0.5, "solo": true, "muted": false})).unwrap();
    assert!(t.a().st.tracks.iter().any(|x| x.id == tr && x.gain == 0.5 && x.solo));
    mc(&t, "set_track", json!({"id": tr, "solo": false})).unwrap();
    let nt = mc(&t, "add_track", json!({})).unwrap()["id"].as_u64().unwrap();
    mc(&t, "move_clip", json!({"id": b, "start": 6.0, "track": nt})).unwrap();
    assert_eq!((t.clip(b).start, t.clip(b).track), (6.0, nt));
    mc(&t, "move_clip", json!({"id": b, "start": 5.0, "track": tr})).unwrap();
    // borrar con ripple: `right` [2,3) sale y b (5) retrocede 1 s
    mc(&t, "delete_clip", json!({"id": right, "ripple": true})).unwrap();
    assert!((t.clip(b).start - 4.0).abs() < 1e-9, "ripple: {}", t.clip(b).start);
    mc(&t, "delete_clip", json!({"id": a})).unwrap();
    assert!(t.a().st.clip(a).is_none());
    // cada herramienta es un paso de deshacer
    mc(&t, "undo", json!({})).unwrap();
    assert!(t.a().st.clip(a).is_some());
    mc(&t, "redo", json!({})).unwrap();
    assert!(t.a().st.clip(a).is_none());
    t.frames(3);
    // región y exportación de audio
    assert!(mc(&t, "export_audio", json!({"path": root().join("out/mcp_r.wav").to_str().unwrap(), "region": true})).is_err());
    mc(&t, "set_region", json!({"in": 4.0, "out": 5.0})).unwrap();
    assert_eq!(t.a().st.region, Some((4.0, 5.0)));
    let out = root().join("out/mcp_r.wav");
    mc(&t, "export_audio", json!({"path": out.to_str().unwrap(), "region": true})).unwrap();
    assert!((dur_of(&out) - 1.0).abs() < 0.1);
    mc(&t, "clear_region", json!({})).unwrap();
    assert!(t.a().st.region.is_none());
    // cabezal y reproducción
    mc(&t, "set_playhead", json!({"t": 4.5})).unwrap();
    assert_eq!(t.a().playhead, 4.5);
    // guardar / abrir / get_state de ida y vuelta
    let f = root().join("out/mcp_proj/proyecto.json");
    mc(&t, "save_project", json!({"path": f.to_str().unwrap()})).unwrap();
    let before = t.a().st.clone();
    let state = mc(&t, "get_state", json!({})).unwrap();
    assert_eq!(serde_json::from_value::<Project>(state["project"].clone()).unwrap(), before);
    mc(&t, "new_project", json!({})).unwrap();
    assert!(t.a().st.clips.is_empty());
    mc(&t, "open_project", json!({"path": f.to_str().unwrap()})).unwrap();
    assert_eq!(t.a().st, before);
}

#[test]
fn mcp_socket_reaches_ui_thread_through_msg_channel() {
    use serde_json::json;
    let t = T::new();
    assert_eq!(mcp::sock_path(), root().join("run/sampler.sock"));
    t.a().start_mcp_server();
    let path = mcp::sock_path();
    let h = std::thread::spawn(move || {
        let s = mcp::socket_call_at(&path, "add_track", &json!({}), false);
        let g = mcp::socket_call_at(&path, "get_state", &json!({}), false);
        let e = mcp::socket_call_at(&path, "nada", &json!({}), false);
        (s, g, e)
    });
    for _ in 0..1000 {
        t.a().handle_messages();
        if h.is_finished() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let (s, g, e) = h.join().unwrap();
    let id = s.unwrap()["id"].as_u64().unwrap();
    assert!(g.unwrap()["project"]["tracks"].as_array().unwrap().iter().any(|x| x["id"] == id));
    assert!(e.unwrap_err().contains("desconocida"));
    assert!(t.a().st.tracks.iter().any(|x| x.id == id));
}

#[test]
fn eco_mode_toggle_and_feathering() {
    let mut t = T::new();
    let before = t.a().eco();
    t.a().toggle_eco();
    assert_eq!(t.a().eco(), !before);
    assert_eq!(t.a().cfg.eco, Some(!before));
    let feather = t.a().ctx.tessellation_options(|o| o.feathering);
    assert_eq!(feather, before, "modo ahorro = sin suavizado de bordes");
    t.a().toggle_eco();
    assert_eq!(t.a().eco(), before);
    t.frames(2);
}
