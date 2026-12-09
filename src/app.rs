use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use eframe::egui::{self, Button, Color32, RichText, vec2};

use crate::audio::{self, AudioData, Item, PlayMode, Player, SR};
use crate::demucs::{self, WorkerMsg};
use crate::model::*;

pub const ACCENT: Color32 = Color32::from_rgb(59, 130, 246);
pub const GREEN: Color32 = Color32::from_rgb(34, 197, 94);
pub const AMBER: Color32 = Color32::from_rgb(245, 158, 11);
pub const RED: Color32 = Color32::from_rgb(239, 68, 68);

pub fn kind_color(k: Kind) -> Color32 {
    match k {
        Kind::Voice => ACCENT,
        Kind::Instrumental => GREEN,
        Kind::Meme => AMBER,
    }
}

pub fn fmt_time(t: f64) -> String {
    let t = t.max(0.0);
    let m = (t / 60.0) as u32;
    format!("{m}:{:05.2}", t - m as f64 * 60.0)
}

pub fn primary_button(text: &str) -> Button<'static> {
    Button::new(RichText::new(text.to_string()).color(Color32::WHITE).strong()).fill(ACCENT).min_size(vec2(0.0, 26.0))
}

pub enum Msg {
    Decoded { id: u64, res: Result<AudioData, String> },
    Worker(WorkerMsg),
    Installed(Result<(), String>),
    Stretched { key: (u64, u32), res: Result<AudioData, String> },
    LinkProgress(f32),
    LinkDone(Result<PathBuf, String>),
    /// llamada de control (MCP) desde el hilo del socket
    Mcp { req: mcp::McpReq, reply: mpsc::Sender<Result<serde_json::Value, String>> },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DragMode {
    Move,
    Left,
    Right,
}

#[derive(Clone)]
pub struct ItemDrag {
    pub id: u64,
    pub mode: DragMode,
    pub start: f64,
    pub len: f64,
    pub offset: f64,
    /// (id, inicio, índice de pista) de todos los clips arrastrados
    pub group: Vec<(u64, f64, usize)>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum SepSrc {
    Clip(u64),
    Asset(u64),
}

pub struct SepWindow {
    pub src: SepSrc,
    /// vocals, no_vocals, drums, bass, other, no_drums
    pub stems: [bool; 6],
    pub hq: bool,
    /// 0 = Importados, 1 = pistas nuevas del timeline, 2 = reemplazar el clip
    pub dest: u8,
    pub demucs_ok: bool,
}

/// Última configuración usada en el separador (se recuerda entre sesiones).
#[derive(serde::Serialize, serde::Deserialize)]
struct SepCfg {
    stems: [bool; 6],
    hq: bool,
    dest: u8,
}
fn sep_cfg_file() -> PathBuf {
    layout_file().with_file_name("separador.json")
}

/// Ajustes generales que se recuerdan entre sesiones (~/.config/sampler/config.json).
#[derive(serde::Serialize, serde::Deserialize, Clone)]
#[serde(default)]
pub struct Config {
    /// imán: los clips se pegan a bordes y al cabezal
    pub snap: bool,
    /// últimos proyectos abiertos o guardados (el más nuevo primero)
    pub recents: Vec<PathBuf>,
    /// modo ahorro (None = automático: activo en equipos con poca CPU o RAM)
    pub eco: Option<bool>,
}
impl Default for Config {
    fn default() -> Self {
        Self { snap: true, recents: vec![], eco: None }
    }
}

/// ¿Equipo modesto? (4 hilos o menos, o 4 GB de RAM o menos)
pub fn weak_hardware() -> bool {
    let cpus = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    let ram_kb = std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|m| m.lines().find(|l| l.starts_with("MemTotal:")).and_then(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok()))
        .unwrap_or(u64::MAX);
    cpus <= 4 || ram_kb <= 4 * 1024 * 1024
}
fn config_file() -> PathBuf {
    layout_file().with_file_name("config.json")
}
const MAX_RECENTS: usize = 8;

/// Copia de recuperación del proyecto (autoguardado). Los audios ya viven en `project_dir`.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Recovery {
    pub project: Project,
    #[serde(default)]
    pub project_file: Option<PathBuf>,
    #[serde(default)]
    pub project_dir: Option<PathBuf>,
}
fn home_dir() -> PathBuf {
    PathBuf::from(std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap_or_else(|_| ".".into()))
}
/// $XDG_CONFIG_HOME/sampler o ~/.config/sampler
pub fn config_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home_dir().join(".config")).join("sampler")
}
/// $XDG_CACHE_HOME/sampler o ~/.cache/sampler
pub fn cache_root() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home_dir().join(".cache")).join("sampler")
}
fn recovery_file() -> PathBuf {
    cache_root().join("autosave/recovery.json")
}
const AUTOSAVE_SECS: u64 = 60;
static WEAK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
/// Intervalo entre cuadros de la interfaz mientras se reproduce.
pub const PLAY_FRAME: Duration = Duration::from_millis(33);
/// En modo ahorro: ~15 cuadros por segundo.
pub const PLAY_FRAME_ECO: Duration = Duration::from_millis(66);

/// yt-dlp en el PATH o en ~/.local/bin (el PATH de un AppImage puede no tenerlo).
fn find_ytdlp() -> Option<PathBuf> {
    let home = std::env::var("HOME").unwrap_or_default();
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    dirs.push(PathBuf::from(&home).join(".local/bin"));
    dirs.push(PathBuf::from("/usr/local/bin"));
    dirs.push(PathBuf::from("/usr/bin"));
    dirs.into_iter().map(|d| d.join("yt-dlp")).find(|p| p.is_file())
}

pub const STEMS: [&str; 6] = ["vocals", "no_vocals", "drums", "bass", "other", "no_drums"];

pub struct SepJob {
    pub id: u64,
    pub name: String,
    pub started: Instant,
    pub dest: u8,
    pub clip: Option<u64>,
    pub place_at: f64,
    pub length: f64,
    pub fx: Fx,
    pub progress: f32,
}

pub struct TrimWindow {
    pub asset: u64,
    pub start: f64,
    pub end: f64,
    pub name: String,
    pub handle: Option<u8>,
    /// parte visible (zoom) en segundos
    pub v0: f64,
    pub v1: f64,
}

pub struct MiniPlayer {
    pub asset: u64,
    pub pos: f64,
}

pub struct Toast {
    pub text: String,
    pub color: Color32,
    pub at: Instant,
    pub secs: f32,
}

/// Paneles acomodables (pestañas que se arrastran y dividen).
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Pane {
    Library,
    Properties,
    Timeline,
}

pub struct App {
    pub ctx: egui::Context,
    pub st: Project,
    committed: Project,
    undo: Vec<Project>,
    pub redo: Vec<Project>,
    pub project_dir: Option<PathBuf>,
    pub project_file: Option<PathBuf>,
    pub audio: HashMap<u64, Arc<AudioData>>,
    pub failed: HashMap<u64, String>,
    tx: mpsc::Sender<Msg>,
    rx: mpsc::Receiver<Msg>,
    pub player: Player,
    pub playhead: f64,
    pub zoom: f32,
    pub sel_clip: Option<u64>,
    pub sel: BTreeSet<u64>,
    pub sel_lib: Option<u64>,
    pub drag: Option<ItemDrag>,
    /// None = arrastrando cabezal, Some(t) = marcando rango desde t
    pub ruler_drag: Option<Option<f64>>,
    /// (tiempo inicial, y relativa, selección previa)
    pub marquee: Option<(f64, f32, BTreeSet<u64>)>,
    pub lib_drag: Option<u64>,
    pub clipboard: Vec<Clip>,
    pub track_renaming: Option<(u64, String)>,
    pub follow: bool,
    pub arrow_hold: Option<Instant>,
    live: Option<Project>,
    live_at: Instant,
    live_n: usize,
    pub trim: Option<TrimWindow>,
    pub mini: Option<MiniPlayer>,
    pub sep: Option<SepWindow>,
    pub jobs: Vec<SepJob>,
    next_job: u64,
    pub installing: bool,
    pub toasts: Vec<Toast>,
    pub highlight: HashMap<u64, Instant>,
    pub renaming: Option<(u64, String)>,
    pub show_help: bool,
    pub show_about: bool,
    title: String,
    pub tl_pending: Option<(f32, f32)>,
    pub pinch: f32,
    gestures: Option<mpsc::Receiver<f32>>,
    /// (x del segundo 0, y de la primera pista) en pantalla; solo para tests
    #[cfg(test)]
    pub tl_geo: (f32, f32),
    pub worker: Option<demucs::Worker>,
    worker_idle: Option<Instant>,
    pub dock: egui_dock::DockState<Pane>,
    /// pantalla de inicio (proyecto nuevo, abrir, recientes)
    pub home: bool,
    pub cfg: Config,
    /// recuperación pendiente de un cierre inesperado (se ofrece en la pantalla de inicio)
    pub recovery: Option<Recovery>,
    /// último estado guardado o autoguardado (None = siempre sucio)
    autosave_ref: Option<Project>,
    /// último estado ya corregido por fix_tracks / clamp_lengths (y nº de fuentes decodificadas)
    fixed_ref: Option<(Project, usize)>,
    clamped_ref: Option<(Project, usize)>,
    autosave_at: Instant,
    /// versiones con velocidad cambiada (sin tono) por (asset, velocidad en milésimas)
    stretch: HashMap<(u64, u32), Arc<AudioData>>,
    stretch_busy: HashSet<(u64, u32)>,
    pub show_link: bool,
    pub link_url: String,
    /// descarga con yt-dlp en curso (progreso 0..1)
    pub link_job: Option<f32>,
}

fn layout_file() -> PathBuf {
    config_dir().join("layout.json")
}

fn load_dock() -> egui_dock::DockState<Pane> {
    let need = [Pane::Library, Pane::Properties, Pane::Timeline];
    std::fs::read_to_string(layout_file())
        .ok()
        .and_then(|s| serde_json::from_str::<egui_dock::DockState<Pane>>(&s).ok())
        .filter(|d| {
            let tabs: Vec<Pane> = d.iter_all_tabs().map(|(_, t)| *t).collect();
            tabs.len() == need.len() && need.iter().all(|p| tabs.contains(p))
        })
        .unwrap_or_else(default_dock)
}

pub fn default_dock() -> egui_dock::DockState<Pane> {
    let mut d = egui_dock::DockState::new(vec![Pane::Timeline]);
    let surf = d.main_surface_mut();
    let [_, left] = surf.split_left(egui_dock::NodeIndex::root(), 0.18, vec![Pane::Library]);
    surf.split_below(left, 0.6, vec![Pane::Properties]);
    d
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let g = crate::gestures::start(cc);
        let mut app = Self::with_ctx(cc.egui_ctx.clone());
        app.gestures = g;
        app.apply_eco();
        app.start_mcp_server();
        if let Some(p) = std::env::args().nth(1) {
            app.load_project(Path::new(&p));
        }
        app
    }

    /// Construye la app sin ventana (también lo usan los tests).
    pub fn with_ctx(ctx: egui::Context) -> Self {
        let mut v = egui::Visuals::dark();
        v.panel_fill = Color32::from_rgb(30, 31, 34);
        v.window_fill = Color32::from_rgb(37, 38, 42);
        v.extreme_bg_color = Color32::from_rgb(22, 23, 25);
        v.faint_bg_color = Color32::from_rgb(40, 41, 45);
        v.selection.bg_fill = ACCENT;
        v.hyperlink_color = ACCENT;
        ctx.set_visuals(v);
        ctx.style_mut(|s| {
            s.spacing.scroll = egui::style::ScrollStyle::floating();
            s.spacing.item_spacing = vec2(6.0, 6.0);
            s.spacing.button_padding = vec2(8.0, 4.0);
            s.spacing.interact_size.y = 24.0;
        });
        let (tx, rx) = mpsc::channel();
        let st = Project::new();
        let dock = load_dock();
        // menos fragmentación y memoria devuelta al sistema
        #[cfg(target_os = "linux")]
        unsafe {
            libc::mallopt(libc::M_ARENA_MAX, 2);
            libc::mallopt(libc::M_MMAP_THRESHOLD, 1 << 20);
        }
        std::thread::spawn(audio::clean_cache);
        let mut app = Self {
            ctx,
            committed: st.clone(),
            st,
            undo: vec![],
            redo: vec![],
            project_dir: None,
            project_file: None,
            audio: HashMap::new(),
            failed: HashMap::new(),
            tx,
            rx,
            player: Player::new(),
            playhead: 0.0,
            zoom: 1.0,
            sel_clip: None,
            sel: BTreeSet::new(),
            sel_lib: None,
            drag: None,
            ruler_drag: None,
            marquee: None,
            lib_drag: None,
            clipboard: Vec::new(),
            track_renaming: None,
            follow: true,
            arrow_hold: None,
            live: None,
            live_at: Instant::now(),
            live_n: 0,
            trim: None,
            mini: None,
            sep: None,
            jobs: vec![],
            next_job: 1,
            installing: false,
            toasts: vec![],
            highlight: HashMap::new(),
            renaming: None,
            show_help: false,
            show_about: false,
            title: String::new(),
            tl_pending: None,
            pinch: 1.0,
            gestures: None,
            #[cfg(test)]
            tl_geo: (0.0, 0.0),
            worker: None,
            worker_idle: None,
            dock,
            home: true,
            cfg: std::fs::read_to_string(config_file()).ok().and_then(|s| serde_json::from_str::<Config>(&s).ok()).unwrap_or_default(),
            recovery: std::fs::read_to_string(recovery_file()).ok().and_then(|s| serde_json::from_str::<Recovery>(&s).ok()),
            autosave_ref: None,
            fixed_ref: None,
            clamped_ref: None,
            autosave_at: Instant::now(),
            stretch: HashMap::new(),
            stretch_busy: HashSet::new(),
            show_link: false,
            link_url: String::new(),
            link_job: None,
        };
        app.autosave_ref = Some(app.st.clone());
        app.cfg.recents.retain(|p| p.exists());
        if app.recovery.is_none() {
            let _ = std::fs::remove_file(recovery_file());
        }
        app
    }

    pub fn save_layout(&self) {
        if let Ok(s) = serde_json::to_string(&self.dock) {
            let f = layout_file();
            if let Some(d) = f.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let _ = std::fs::write(f, s);
        }
    }

    /// Proyecto nuevo (desde la pantalla de inicio).
    pub fn start_new(&mut self) {
        self.new_project();
        self.home = false;
    }

    pub fn asset_path(&self, id: u64) -> Option<PathBuf> {
        Some(self.project_dir.as_ref()?.join(&self.st.asset(id)?.file))
    }

    /// Un clip no puede durar más de lo que queda de su fuente a su velocidad (p. ej. al acelerarlo).
    fn clamp_lengths(&mut self) {
        let n = self.audio.len();
        if self.clamped_ref.as_ref().is_some_and(|(p, k)| *k == n && *p == self.st) {
            return;
        }
        self.clamp_lengths_now();
        self.clamped_ref = Some((self.st.clone(), n));
    }

    fn clamp_lengths_now(&mut self) {
        let ids: Vec<(u64, f64)> = self
            .st
            .clips
            .iter()
            .filter_map(|c| {
                let max = ((self.audio.get(&c.asset)?.duration() - c.offset) / c.fx.ratio()).max(0.05);
                (c.length > max + 1e-6).then_some((c.id, max))
            })
            .collect();
        for (id, max) in ids {
            if let Some(c) = self.st.clip_mut(id) {
                c.length = max;
            }
        }
    }

    /// Clips en una pista que ya no existe (archivo dañado): a la primera pista.
    fn fix_tracks(&mut self) {
        if self.fixed_ref.as_ref().is_some_and(|(p, _)| *p == self.st) {
            return;
        }
        // un proyecto sin pistas no deja dónde soltar nada
        if self.st.tracks.is_empty() {
            self.st.add_track();
        }
        let lost: Vec<u64> = self.st.clips.iter().filter(|c| self.st.track_index(c.track).is_none()).map(|c| c.id).collect();
        for id in lost {
            let tid = self.track_for(None);
            if let Some(c) = self.st.clip_mut(id) {
                c.track = tid;
            }
        }
        self.fixed_ref = Some((self.st.clone(), 0));
    }

    /// Pista donde va un clip: la indicada si existe, si no la primera (o una nueva).
    pub fn track_for(&mut self, preferred: Option<u64>) -> u64 {
        preferred.filter(|p| self.st.track_index(*p).is_some()).or_else(|| self.st.tracks.first().map(|t| t.id)).unwrap_or_else(|| self.st.add_track())
    }

    // ---------- borrado y navegación ----------
    pub fn ripple_delete(&mut self) {
        let ids = self.selected_ids();
        if ids.is_empty() {
            return;
        }
        let gone: Vec<Clip> = self.st.clips.iter().filter(|c| ids.contains(&c.id)).cloned().collect();
        self.st.clips.retain(|c| !ids.contains(&c.id));
        let tracks: BTreeSet<u64> = gone.iter().map(|c| c.track).collect();
        for t in tracks {
            // intervalos borrados de la pista, unidos
            let mut iv: Vec<(f64, f64)> = gone.iter().filter(|c| c.track == t).map(|c| (c.start, c.end())).collect();
            iv.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut merged: Vec<(f64, f64)> = Vec::new();
            for (a, b) in iv {
                match merged.last_mut() {
                    Some(l) if a <= l.1 => l.1 = l.1.max(b),
                    _ => merged.push((a, b)),
                }
            }
            for c in self.st.clips.iter_mut().filter(|c| c.track == t) {
                let shift: f64 = merged.iter().filter(|m| m.1 <= c.start + 1e-6).map(|m| m.1 - m.0).sum();
                c.start = (c.start - shift).max(0.0);
            }
        }
        self.clear_sel();
    }

    /// Mueve el cabezal `n` pasos finos (1/30 s).
    pub fn step_frames(&mut self, n: i64) {
        self.player.stop();
        let fps = 30.0;
        self.playhead = (((self.playhead * fps).round() + n as f64) / fps).max(0.0);
    }

    // ---------- avisos ----------
    pub fn toast(&mut self, t: impl Into<String>) {
        self.toasts.push(Toast { text: t.into(), color: ACCENT, at: Instant::now(), secs: 4.0 });
    }
    pub fn toast_ok(&mut self, t: impl Into<String>) {
        self.toasts.push(Toast { text: t.into(), color: GREEN, at: Instant::now(), secs: 6.0 });
    }
    pub fn toast_err(&mut self, t: impl Into<String>) {
        self.toasts.push(Toast { text: t.into(), color: RED, at: Instant::now(), secs: 12.0 });
    }

    // ---------- deshacer ----------
    fn commit_if_idle(&mut self, ctx: &egui::Context) {
        let busy = ctx.input(|i| i.pointer.any_down()) || ctx.wants_keyboard_input() || self.arrow_hold.is_some();
        if !busy {
            self.commit_now();
        }
    }
    /// Cierra el paso de deshacer actual si hubo cambios.
    pub fn commit_now(&mut self) {
        if self.st != self.committed {
            let prev = std::mem::replace(&mut self.committed, self.st.clone());
            self.undo.push(prev);
            if self.undo.len() > 200 {
                self.undo.remove(0);
            }
            self.redo.clear();
        }
    }
    pub fn undo(&mut self) {
        if self.st != self.committed {
            let prev = std::mem::replace(&mut self.committed, self.st.clone());
            self.undo.push(prev);
        }
        if let Some(p) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.st, p.clone()));
            self.committed = p;
        } else {
            self.toast("Nada que deshacer");
        }
    }
    pub fn redo(&mut self) {
        if let Some(p) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.st, p.clone()));
            self.committed = p;
        }
    }

    /// Lo que suena de un clip (todo en tiempo real, sin copias); `origin` (s) se resta de su inicio.
    /// Aplica el volumen de la pista y usa la versión estirada si ya está lista.
    fn clip_item(&self, c: &Clip, origin: f64) -> Option<Item> {
        let at = ((c.start - origin).max(0.0) * SR as f64) as usize;
        let mut fx = c.fx.clone();
        fx.volume *= self.st.tracks.iter().find(|t| t.id == c.track).map_or(1.0, |t| t.gain);
        let (data, off) = match fx.tempo_key().and_then(|k| self.stretch.get(&(c.asset, k)).map(|d| (d, k))) {
            Some((d, k)) => {
                fx.tempo = 1.0;
                (d.clone(), c.offset / (k as f64 / 1000.0))
            }
            // aún no está lista: remuestreo simple con la razón completa (cambia el tono)
            None => (self.audio.get(&c.asset)?.clone(), c.offset),
        };
        let mut it = Item::new(at, data, off, c.length, &fx);
        it.key = c.id;
        Some(it)
    }

    /// Clips que se oyen: sin silenciar y, si hay alguna pista en solo, solo esas.
    fn audible_clips(&self) -> Vec<Clip> {
        let any_solo = self.st.tracks.iter().any(|t| t.solo);
        let silent: HashSet<u64> = self.st.tracks.iter().filter(|t| t.muted || (any_solo && !t.solo)).map(|t| t.id).collect();
        self.st.clips.iter().filter(|c| !c.muted && !silent.contains(&c.track)).cloned().collect()
    }

    pub fn timeline_items(&mut self) -> Vec<Item> {
        self.audible_clips().iter().filter_map(|c| self.clip_item(c, 0.0)).collect()
    }

    /// Items para exportar (todo o una región); genera sin prisa las versiones estiradas que falten.
    pub fn export_items(&mut self, range: Option<(f64, f64)>) -> Vec<Item> {
        self.stretch_sync();
        let (a, b) = range.unwrap_or((0.0, f64::MAX));
        let mut v = Vec::new();
        for mut c in self.audible_clips() {
            if c.end() <= a || c.start >= b {
                continue;
            }
            if c.start < a {
                let d = a - c.start;
                c.offset += d * c.fx.ratio();
                c.length -= d;
                c.start = a;
                c.fx.fade_in = 0.0;
            }
            if c.end() > b {
                c.length = b - c.start;
                c.fx.fade_out = 0.0;
            }
            v.extend(self.clip_item(&c, a));
        }
        v
    }

    fn stretch_jobs(&self) -> Vec<((u64, u32), PathBuf)> {
        let mut v: Vec<((u64, u32), PathBuf)> = Vec::new();
        for c in &self.st.clips {
            let Some(k) = c.fx.tempo_key() else { continue };
            let key = (c.asset, k);
            if self.stretch.contains_key(&key) || self.stretch_busy.contains(&key) || v.iter().any(|j| j.0 == key) {
                continue;
            }
            if self.audio.get(&c.asset).is_some_and(|d| !d.is_silent()) {
                if let Some(p) = self.asset_path(c.asset) {
                    v.push((key, p));
                }
            }
        }
        v
    }

    /// Pide en segundo plano las versiones estiradas que falten (no mientras se arrastra un control).
    fn request_stretches(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.pointer.any_down()) {
            return;
        }
        for (key, path) in self.stretch_jobs() {
            self.stretch_busy.insert(key);
            let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
            std::thread::spawn(move || {
                let res = audio::stretched(&path, key.1);
                let _ = tx.send(Msg::Stretched { key, res });
                ctx.request_repaint();
            });
        }
    }

    /// Igual, pero esperando (para exportar).
    fn stretch_sync(&mut self) {
        for (key, path) in self.stretch_jobs() {
            match audio::stretched(&path, key.1) {
                Ok(d) => {
                    self.stretch.insert(key, Arc::new(d));
                }
                Err(e) => self.toast_err(format!("No se pudo cambiar la velocidad sin tono: {e}")),
            }
        }
    }

    /// Junta los clips seleccionados en un solo audio nuevo.
    pub fn join_clips(&mut self) {
        let sel = self.selected_clips();
        let clips: Vec<Clip> = sel.into_iter().filter(|c| !c.muted).collect();
        if clips.len() < 2 {
            self.toast("Selecciona 2 o más clips para unirlos (encierra con el mouse o Ctrl+clic)");
            return;
        }
        let t0 = clips.iter().map(|c| c.start).fold(f64::MAX, f64::min);
        // en orden de inicio (y de pista si empatan), uno pegado al otro: sin silencios entre ellos
        let mut order = clips.clone();
        order.sort_by(|a, b| a.start.total_cmp(&b.start).then(self.st.track_index(a.track).cmp(&self.st.track_index(b.track))));
        let mut cursor = 0.0;
        let mut items = Vec::new();
        for c in &order {
            let mut cc = c.clone();
            cc.start = cursor;
            if let Some(it) = self.clip_item(&cc, 0.0) {
                items.push(it);
            }
            cursor += c.length;
        }
        let dir = match self.ensure_dir() {
            Ok(d) => d,
            Err(e) => return self.toast_err(e),
        };
        let n = self.st.assets.iter().filter(|a| a.name.starts_with("Unión")).count() + 1;
        let name = format!("Unión {n}");
        let (dst, rel) = Self::unique_audio_path(&dir, &format!("{name}.wav"));
        let len = match audio::write_wav_items(&dst, items, 0) {
            Ok(frames) => cursor.min(frames as f64 / SR as f64),
            Err(e) => return self.toast_err(format!("No se pudo unir: {e}")),
        };
        let data = match audio::decode_file(&dst) {
            Ok(d) => d,
            Err(e) => return self.toast_err(format!("No se pudo unir: {e}")),
        };
        let track = clips.iter().filter_map(|c| self.st.track_index(c.track)).min().map(|i| self.st.tracks[i].id);
        let aid = self.st.new_id();
        self.st.assets.push(Asset { id: aid, name: name.clone(), file: rel, kind: Kind::Meme });
        self.audio.insert(aid, Arc::new(data));
        let ids: Vec<u64> = clips.iter().map(|c| c.id).collect();
        self.st.clips.retain(|c| !ids.contains(&c.id));
        let id = self.st.new_id();
        let track = self.track_for(track);
        self.st.clips.push(Clip { id, asset: aid, name: name.clone(), track, start: t0, offset: 0.0, length: len, fx: Fx::default(), muted: false });
        self.select_only(id);
        self.highlight.insert(id, Instant::now());
        self.toast_ok(format!("{} clips unidos en «{name}»", ids.len()));
    }

    pub fn ensure_worker(&mut self) -> Result<(), String> {
        if self.worker.is_none() {
            let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
            self.worker = Some(demucs::Worker::spawn(move |m| {
                let _ = tx.send(Msg::Worker(m));
                ctx.request_repaint();
            })?);
        }
        Ok(())
    }

    // ---------- audio / biblioteca ----------
    pub fn ensure_dir(&mut self) -> Result<PathBuf, String> {
        if let Some(d) = &self.project_dir {
            return Ok(d.clone());
        }
        let home = home_dir();
        let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let d = PathBuf::from(home).join("Sampler").join(format!("proyecto-{ts}"));
        std::fs::create_dir_all(d.join("audio")).map_err(|e| e.to_string())?;
        self.project_dir = Some(d.clone());
        Ok(d)
    }

    fn unique_audio_path(dir: &Path, file_name: &str) -> (PathBuf, String) {
        let adir = dir.join("audio");
        let _ = std::fs::create_dir_all(&adir);
        let p = Path::new(file_name);
        let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("audio").replace(['/', '\\'], "_");
        let ext = p.extension().and_then(|s| s.to_str()).map(|e| format!(".{e}")).unwrap_or_default();
        let mut name = format!("{stem}{ext}");
        let mut n = 2;
        while adir.join(&name).exists() {
            name = format!("{stem} ({n}){ext}");
            n += 1;
        }
        (adir.join(&name), format!("audio/{name}"))
    }

    pub fn import_file(&mut self, src: &Path, kind: Kind, name: Option<String>) -> Option<u64> {
        let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
        if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif") {
            self.toast_err("Sampler solo trabaja con audio: importa un audio o un video (se usa su sonido)");
            return None;
        }
        let res = (|| {
            let dir = self.ensure_dir()?;
            let fname = src.file_name().and_then(|s| s.to_str()).ok_or("nombre inválido")?.to_string();
            let fname = match &name {
                Some(n) => format!("{n}.{}", src.extension().and_then(|e| e.to_str()).unwrap_or("wav")),
                None => fname,
            };
            // lo descargado ya está en la carpeta de audio del proyecto: no se copia
            if name.is_none() && src.parent() == Some(dir.join("audio").as_path()) {
                return Ok::<_, String>((src.to_path_buf(), format!("audio/{fname}")));
            }
            let (dst, rel) = Self::unique_audio_path(&dir, &fname);
            std::fs::copy(src, &dst).map_err(|e| e.to_string())?;
            Ok::<_, String>((dst, rel))
        })();
        match res {
            Ok((dst, rel)) => {
                let id = self.st.new_id();
                let name = name.unwrap_or_else(|| src.file_stem().and_then(|s| s.to_str()).unwrap_or("audio").to_string());
                self.st.assets.push(Asset { id, name, file: rel, kind });
                self.load_asset(id, dst);
                self.highlight.insert(id, Instant::now());
                Some(id)
            }
            Err(e) => {
                self.toast_err(format!("No se pudo importar {}: {e}", src.display()));
                None
            }
        }
    }

    fn load_asset(&mut self, id: u64, path: PathBuf) {
        self.failed.remove(&id);
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            // audios y videos (de estos se toma el sonido) se decodifican igual
            let res = audio::decode_file(&path);
            let _ = tx.send(Msg::Decoded { id, res });
            ctx.request_repaint();
        });
    }

    /// Descarga un enlace (YouTube, TikTok…) con yt-dlp a la carpeta de audio del proyecto.
    pub fn start_link_import(&mut self) {
        let url = self.link_url.trim().to_string();
        if url.is_empty() {
            return self.toast("Pega primero un enlace");
        }
        if self.link_job.is_some() {
            return self.toast("Ya hay una descarga en curso…");
        }
        let Some(bin) = find_ytdlp() else {
            return self.toast_err("No se encontró yt-dlp (ni en el PATH ni en ~/.local/bin). Instálalo con el gestor de paquetes (en Arch/CachyOS: sudo pacman -S yt-dlp) o con: pipx install yt-dlp");
        };
        let dir = match self.ensure_dir() {
            Ok(d) => d.join("audio"),
            Err(e) => return self.toast_err(e),
        };
        let _ = std::fs::create_dir_all(&dir);
        let mut args: Vec<String> = ["--no-playlist", "--no-warnings", "--newline", "--progress", "--progress-template", "download:PCT %(progress._percent_str)s", "--print", "after_move:filepath", "-o"]
            .map(String::from)
            .to_vec();
        args.push(dir.join("%(title).80s.%(ext)s").to_string_lossy().into_owned());
        args.extend(["-x", "--audio-format", "mp3", "--audio-quality", "0"].map(String::from));
        args.push(url);
        self.link_job = Some(0.0);
        self.show_link = false;
        self.link_url.clear();
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            use std::io::{BufRead, Read};
            let res = (|| {
                let mut path_env = std::env::var_os("PATH").unwrap_or_default();
                if let Some(h) = std::env::var_os("HOME") {
                    let mut v = std::env::split_paths(&path_env).collect::<Vec<_>>();
                    v.push(PathBuf::from(h).join(".local/bin"));
                    path_env = std::env::join_paths(v).unwrap_or(path_env);
                }
                let mut child = std::process::Command::new(&bin)
                    .args(&args)
                    .env("PATH", path_env)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::piped())
                    .spawn()
                    .map_err(|e| format!("no se pudo ejecutar yt-dlp: {e}"))?;
                let mut err = child.stderr.take();
                let err_t = std::thread::spawn(move || {
                    let mut s = String::new();
                    if let Some(e) = err.as_mut() {
                        let _ = e.read_to_string(&mut s);
                    }
                    s
                });
                let mut last = None;
                if let Some(o) = child.stdout.take() {
                    for l in std::io::BufReader::new(o).lines().map_while(Result::ok) {
                        if let Some(p) = l.strip_prefix("PCT ") {
                            if let Ok(v) = p.trim().trim_end_matches('%').trim().parse::<f32>() {
                                let _ = tx.send(Msg::LinkProgress((v / 100.0).clamp(0.0, 1.0)));
                                ctx.request_repaint();
                            }
                        } else if !l.trim().is_empty() {
                            last = Some(l.trim().to_string());
                        }
                    }
                }
                let st = child.wait().map_err(|e| e.to_string())?;
                let err = err_t.join().unwrap_or_default();
                if !st.success() {
                    let m = err.lines().rev().find(|l| l.contains("ERROR")).or(err.lines().last()).unwrap_or("falló yt-dlp");
                    return Err(m.trim().to_string());
                }
                let p = PathBuf::from(last.ok_or("yt-dlp no indicó el archivo descargado")?);
                if p.is_file() { Ok(p) } else { Err(format!("no se encontró el archivo descargado: {}", p.display())) }
            })();
            let _ = tx.send(Msg::LinkDone(res));
            ctx.request_repaint();
        });
        self.toast("Descargando enlace… puedes seguir trabajando");
    }

    // ---------- región de exportación (entrada / salida) ----------
    pub fn set_region_in(&mut self) {
        let ph = self.playhead.max(0.0);
        let out = self.st.region.map(|r| r.1).filter(|o| *o > ph + 0.01).unwrap_or_else(|| self.st.end_time().max(ph + 1.0));
        self.st.region = Some((ph, out));
    }
    pub fn set_region_out(&mut self) {
        let ph = self.playhead.max(0.0);
        let inp = self.st.region.map(|r| r.0).filter(|i| *i < ph - 0.01).unwrap_or(0.0);
        if ph <= 0.01 {
            return self.toast("Pon el cabezal después del inicio para marcar la salida");
        }
        self.st.region = Some((inp, ph));
    }
    pub fn clear_region(&mut self) {
        self.st.region = None;
    }

    pub fn import_dialog(&mut self) {
        let exts = ["mp3", "wav", "ogg", "flac", "m4a", "aac", "opus", "mp4", "webm", "mkv", "mov", "avi", "m4v"];
        if let Some(files) = rfd::FileDialog::new()
            .set_title("Importar audio")
            .add_filter("Audio (y video, se usa su sonido)", &exts)
            .add_filter("Todos", &["*"])
            .pick_files()
        {
            for f in files {
                self.import_file(&f, Kind::Meme, None);
            }
        }
    }

    pub fn add_to_timeline(&mut self, asset: u64, track: Option<u64>, at: f64) {
        self.add_region(asset, 0.0, f64::INFINITY, None, track, at);
    }

    /// Añade un trozo de un audio al timeline como clip.
    pub fn add_region(&mut self, asset: u64, from: f64, to: f64, name: Option<String>, track: Option<u64>, at: f64) {
        let (Some(d), Some(a)) = (self.audio.get(&asset), self.st.asset(asset)) else {
            self.toast("El audio aún se está cargando…");
            return;
        };
        let to = to.min(d.duration());
        let aname = a.name.clone();
        let pref = track.or_else(|| self.sel_clip.and_then(|c| self.st.clip(c)).map(|c| c.track));
        let track = self.track_for(pref);
        let id = self.st.new_id();
        self.st.clips.push(Clip {
            id,
            asset,
            name: name.unwrap_or(aname),
            track,
            start: at.max(0.0),
            offset: from,
            length: (to - from).max(0.05),
            fx: Fx::default(),
            muted: false,
        });
        self.select_only(id);
    }

    /// Abre el mini reproductor y empieza a sonar.
    pub fn play_asset(&mut self, id: u64) {
        if !self.audio.contains_key(&id) {
            self.toast("El audio aún se está cargando…");
            return;
        }
        self.mini = Some(MiniPlayer { asset: id, pos: 0.0 });
        self.mini_play_from(0.0);
    }
    pub fn mini_play_from(&mut self, pos: f64) {
        let Some(m) = &mut self.mini else { return };
        let Some(d) = self.audio.get(&m.asset) else { return };
        let pos = pos.clamp(0.0, d.duration());
        m.pos = pos;
        let (d, dur) = (d.clone(), d.duration());
        self.player.play_preview(d, pos, dur);
    }
    /// Silencia/activa los clips seleccionados.
    pub fn toggle_mute_clips(&mut self) {
        let ids = self.selected_ids();
        let all_muted = self.st.clips.iter().filter(|c| ids.contains(&c.id)).all(|c| c.muted);
        for c in self.st.clips.iter_mut().filter(|c| ids.contains(&c.id)) {
            c.muted = !all_muted;
        }
    }

    pub fn toggle_play(&mut self) {
        if self.player.is(PlayMode::Timeline) {
            self.player.stop();
            return;
        }
        let items = self.timeline_items();
        self.player.play_mix(items, self.playhead, PlayMode::Timeline);
        self.live = Some(self.st.clone());
        self.live_n = self.audio.len() + self.stretch.len();
    }

    // ---------- selección y edición de clips ----------
    pub fn select_only(&mut self, id: u64) {
        self.sel_clip = Some(id);
        self.sel.clear();
        self.sel.insert(id);
    }
    pub fn clear_sel(&mut self) {
        self.sel_clip = None;
        self.sel.clear();
    }
    pub fn toggle_sel(&mut self, id: u64) {
        if !self.sel.remove(&id) {
            self.sel.insert(id);
        }
        self.sel_clip = if self.sel.contains(&id) { Some(id) } else { self.sel.iter().next().copied() };
    }
    pub fn selected_ids(&self) -> Vec<u64> {
        let mut v: Vec<u64> = self.sel.iter().copied().filter(|id| self.st.clip(*id).is_some()).collect();
        if let Some(p) = self.sel_clip.filter(|p| !v.contains(p) && self.st.clip(*p).is_some()) {
            v.push(p);
        }
        v
    }
    fn selected_clips(&self) -> Vec<Clip> {
        let ids = self.selected_ids();
        self.st.clips.iter().filter(|c| ids.contains(&c.id)).cloned().collect()
    }
    /// Mueve los clips seleccionados (o el cabezal si no hay) un poquito.
    pub fn nudge(&mut self, dt: f64) {
        let ids = self.selected_ids();
        if ids.is_empty() {
            self.playhead = (self.playhead + dt).max(0.0);
            return;
        }
        let min = self.st.clips.iter().filter(|c| ids.contains(&c.id)).map(|c| c.start).fold(f64::MAX, f64::min);
        let dt = dt.max(-min);
        for c in self.st.clips.iter_mut().filter(|c| ids.contains(&c.id)) {
            c.start += dt;
        }
    }
    pub fn select_all(&mut self) {
        self.sel = self.st.clips.iter().map(|c| c.id).collect();
        self.sel_clip = self.sel.iter().next().copied();
    }
    pub fn delete_clip(&mut self) {
        let ids = self.selected_ids();
        self.st.clips.retain(|c| !ids.contains(&c.id));
        self.clear_sel();
    }
    pub fn copy_clip(&mut self) {
        let clips = self.selected_clips();
        if !clips.is_empty() {
            self.toast(format!("{} clip(s) copiado(s): Ctrl+V o clic derecho → Pegar aquí", clips.len()));
            self.clipboard = clips;
        }
    }
    pub fn cut_clip(&mut self) {
        let clips = self.selected_clips();
        if clips.is_empty() {
            return;
        }
        let n = clips.len();
        self.clipboard = clips;
        self.delete_clip();
        self.toast(format!("{n} clip(s) cortado(s): Ctrl+V los pega en el cabezal"));
    }
    pub fn paste_clip(&mut self) {
        self.paste_at(self.playhead, None);
    }
    /// Pega el portapapeles en `at`; si se da `track_idx`, la pista más alta copiada cae ahí.
    pub fn paste_at(&mut self, at: f64, track_idx: Option<usize>) {
        if self.clipboard.is_empty() {
            return;
        }
        let base = self.clipboard.iter().map(|c| c.start).fold(f64::MAX, f64::min);
        let idx_of = |st: &Project, c: &Clip| st.track_index(c.track).unwrap_or(0);
        let top = self.clipboard.iter().map(|c| idx_of(&self.st, c)).min().unwrap_or(0);
        if self.st.tracks.is_empty() {
            self.st.add_track();
        }
        let mut ids = BTreeSet::new();
        for mut c in self.clipboard.clone() {
            let ti = match track_idx {
                Some(t) => t + idx_of(&self.st, &c) - top,
                None => idx_of(&self.st, &c),
            };
            while ti >= self.st.tracks.len() {
                self.st.add_track();
            }
            c.track = self.st.tracks[ti].id;
            c.id = self.st.new_id();
            c.start = at + (c.start - base);
            ids.insert(c.id);
            self.st.clips.push(c);
        }
        self.sel_clip = ids.iter().next().copied();
        self.sel = ids;
    }
    pub fn duplicate_clip(&mut self) {
        let clips = self.selected_clips();
        if clips.is_empty() {
            return;
        }
        let a = clips.iter().map(|c| c.start).fold(f64::MAX, f64::min);
        let b = clips.iter().map(|c| c.end()).fold(0.0, f64::max);
        let mut ids = BTreeSet::new();
        for mut c in clips {
            c.id = self.st.new_id();
            c.start += b - a;
            ids.insert(c.id);
            self.st.clips.push(c);
        }
        self.sel_clip = ids.iter().next().copied();
        self.sel = ids;
    }
    pub fn can_split(&self) -> bool {
        self.sel_clip
            .and_then(|id| self.st.clip(id))
            .is_some_and(|c| self.playhead > c.start + 0.01 && self.playhead < c.end() - 0.01)
    }
    pub fn split_clip(&mut self) {
        let ph = self.playhead;
        let Some(id) = self.sel_clip else {
            self.toast("Selecciona un clip y pon el cabezal donde quieras dividir");
            return;
        };
        if !self.can_split() {
            self.toast("El cabezal debe estar dentro del clip seleccionado");
            return;
        }
        let new_id = self.st.new_id();
        let c = self.st.clip_mut(id).unwrap();
        let mut right = c.clone();
        let cut = ph - c.start;
        c.length = cut;
        c.fx.fade_out = 0.0;
        right.id = new_id;
        right.start = ph;
        right.offset = c.offset + cut * c.fx.ratio();
        right.length -= cut;
        right.fx.fade_in = 0.0;
        self.st.clips.push(right);
        self.select_only(new_id);
    }

    pub fn open_trim(&mut self, asset: u64) {
        let Some(d) = self.audio.get(&asset) else {
            self.toast("El audio aún se está cargando…");
            return;
        };
        let dur = d.duration();
        let name = self.st.asset(asset).map(|a| a.name.clone()).unwrap_or_default();
        self.trim = Some(TrimWindow { asset, start: 0.0, end: dur.min(2.0), name: format!("{name} (recorte)"), handle: None, v0: 0.0, v1: dur });
    }

    pub fn open_separation(&mut self, src: Option<SepSrc>) {
        let src = src.or(self.sel_clip.map(SepSrc::Clip)).or(self.sel_lib.map(SepSrc::Asset));
        let Some(src) = src else {
            self.toast("Selecciona un clip del timeline o un audio de la biblioteca");
            return;
        };
        let ok = demucs::available();
        if ok {
            // precargar el modelo mientras el usuario elige opciones
            if let Err(e) = self.ensure_worker() {
                self.toast_err(e);
            }
        }
        let cfg = std::fs::read_to_string(sep_cfg_file())
            .ok()
            .and_then(|s| serde_json::from_str::<SepCfg>(&s).ok())
            .unwrap_or(SepCfg { stems: [true, true, false, false, false, false], hq: false, dest: 0 });
        self.sep = Some(SepWindow { src, stems: cfg.stems, hq: cfg.hq, dest: cfg.dest.min(2), demucs_ok: ok });
    }

    pub fn sep_info(&self, w: &SepWindow) -> Option<(String, f64)> {
        match w.src {
            SepSrc::Clip(id) => self.st.clip(id).map(|c| (c.name.clone(), c.length)),
            SepSrc::Asset(id) => Some((self.st.asset(id)?.name.clone(), self.audio.get(&id)?.duration())),
        }
    }

    pub fn start_separation(&mut self) {
        let Some(w) = self.sep.take() else { return };
        if let Ok(js) = serde_json::to_string(&SepCfg { stems: w.stems, hq: w.hq, dest: w.dest }) {
            let _ = std::fs::write(sep_cfg_file(), js);
        }
        let res: Result<(), String> = (|| {
            let (name, data, s0, s1, place_at, length, fx) = match w.src {
                SepSrc::Clip(id) => {
                    let c = self.st.clip(id).cloned().ok_or("el clip ya no existe")?;
                    let data = self.audio.get(&c.asset).cloned().ok_or("audio aún cargando")?;
                    let (t0, t1) = (c.start, c.end());
                    let r = c.fx.ratio();
                    let mut fx = c.fx.clone();
                    fx.fade_in = 0.0;
                    fx.fade_out = 0.0;
                    (c.name, data, c.offset + (t0 - c.start) * r, c.offset + (t1 - c.start) * r, t0, t1 - t0, fx)
                }
                SepSrc::Asset(id) => {
                    let data = self.audio.get(&id).cloned().ok_or("audio aún cargando")?;
                    let name = self.st.asset(id).map(|a| a.name.clone()).unwrap_or_default();
                    let d = data.duration();
                    (name, data, 0.0, d, self.playhead, d, Fx::default())
                }
            };
            let dir = self.ensure_dir()?;
            let job = self.next_job;
            self.next_job += 1;
            let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            let work = dir.join("separaciones").join(format!("sep-{ts}-{job}"));
            std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
            let safe: String = name.chars().map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' { c } else { '_' }).collect();
            let input = work.join(format!("{}.wav", if safe.trim().is_empty() { "entrada" } else { safe.trim() }));
            audio::write_wav_items(&input, vec![Item::new(0, data, s0, s1 - s0, &Fx::default())], 0)?;
            self.ensure_worker()?;
            let stems: Vec<&str> = STEMS.iter().zip(w.stems).filter(|(_, on)| *on).map(|(s, _)| *s).collect();
            let model = if w.hq { "htdemucs_ft" } else { "htdemucs" };
            self.worker.as_mut().unwrap().send(job, &input, &work.join("out"), &stems, model)?;
            let clip = match w.src {
                SepSrc::Clip(id) => Some(id),
                SepSrc::Asset(_) => None,
            };
            // reemplazar solo tiene sentido con un clip y una sola pista elegida
            let dest = if w.dest == 2 && (clip.is_none() || stems.len() != 1) { 0 } else { w.dest };
            self.jobs.push(SepJob { id: job, name, started: Instant::now(), dest, clip, place_at, length, fx, progress: 0.0 });
            Ok(())
        })();
        match res {
            Ok(()) => self.toast("Separando… puedes seguir trabajando"),
            Err(e) => self.toast_err(format!("No se pudo iniciar la separación: {e}")),
        }
    }

    fn finish_separation(&mut self, job: u64, res: Result<Vec<(String, PathBuf)>, String>) {
        let Some(pos) = self.jobs.iter().position(|j| j.id == job) else { return };
        let j = self.jobs.remove(pos);
        match res {
            Ok(stems) => {
                let n = stems.len();
                for (stem, path) in stems {
                    let label = demucs::stem_label(&stem);
                    let kind = if stem == "vocals" { Kind::Voice } else { Kind::Instrumental };
                    let Some(aid) = self.import_file(&path, kind, Some(format!("{} - {label}", j.name))) else { continue };
                    if j.dest == 2 {
                        // poner el resultado en el mismo clip, en su mismo lugar
                        if let Some(c) = j.clip.and_then(|id| self.st.clip_mut(id)) {
                            c.asset = aid;
                            c.offset = 0.0;
                            c.length = c.length.min(j.length);
                            c.name = format!("{} - {label}", j.name);
                            let id = c.id;
                            self.highlight.insert(id, Instant::now());
                        }
                    } else if j.dest == 1 {
                        let track = self.st.add_track();
                        if let Some(t) = self.st.tracks.last_mut() {
                            t.name = format!("{} ({label})", j.name);
                        }
                        let id = self.st.new_id();
                        self.st.clips.push(Clip {
                            id,
                            asset: aid,
                            name: format!("{} - {label}", j.name),
                            track,
                            start: j.place_at,
                            offset: 0.0,
                            length: j.length,
                            fx: j.fx.clone(),
                            muted: false,
                        });
                        self.highlight.insert(id, Instant::now());
                    }
                }
                let msg = match j.dest {
                    2 => "el clip fue reemplazado en su lugar".to_string(),
                    1 => format!("{n} pistas nuevas en el timeline"),
                    _ => format!("{n} audio(s) en Importados"),
                };
                self.toast_ok(format!("✔ Separación de «{}» lista: {msg}", j.name));
            }
            Err(e) => self.toast_err(format!("Falló la separación de «{}»: {e}", j.name)),
        }
    }

    pub fn delete_asset(&mut self, id: u64) {
        if self.st.clips.iter().any(|c| c.asset == id) {
            self.toast_err("Ese audio se usa en el timeline; borra primero sus clips");
            return;
        }
        self.st.assets.retain(|a| a.id != id);
        if self.sel_lib == Some(id) {
            self.sel_lib = None;
        }
    }

    // ---------- proyectos ----------
    pub fn new_project(&mut self) {
        self.player.stop();
        self.st = Project::new();
        self.committed = self.st.clone();
        self.undo.clear();
        self.redo.clear();
        self.project_dir = None;
        self.project_file = None;
        self.audio.clear();
        self.stretch.clear();
        self.stretch_busy.clear();
        self.failed.clear();
        self.clear_sel();
        self.sel_lib = None;
        self.playhead = 0.0;
        self.autosave_ref = Some(self.st.clone());
    }

    // ---------- ajustes, recientes y autoguardado ----------
    pub fn save_cfg(&self) {
        let f = config_file();
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Ok(s) = serde_json::to_string_pretty(&self.cfg) {
            let _ = std::fs::write(f, s);
        }
    }

    /// ¿Está activo el modo ahorro (elegido o automático)?
    pub fn eco(&self) -> bool {
        self.cfg.eco.unwrap_or_else(|| *WEAK.get_or_init(weak_hardware))
    }

    /// Aplica el modo ahorro: sin suavizado de bordes (menos vértices que dibujar).
    pub fn apply_eco(&self) {
        let eco = self.eco();
        self.ctx.tessellation_options_mut(|o| o.feathering = !eco);
    }

    pub fn toggle_eco(&mut self) {
        let v = !self.eco();
        self.cfg.eco = Some(v);
        self.save_cfg();
        self.apply_eco();
        self.toast(if v { "⚡ Modo ahorro: menos cuadros por segundo al reproducir y bordes sin suavizar" } else { "Modo ahorro desactivado" });
    }

    pub fn toggle_snap(&mut self) {
        self.cfg.snap = !self.cfg.snap;
        self.save_cfg();
        self.toast(if self.cfg.snap { "Imán activado: los clips se pegan a bordes y cabezal" } else { "Imán desactivado: movimiento libre" });
    }

    fn add_recent(&mut self, p: &Path) {
        let p = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        self.cfg.recents.retain(|r| *r != p && r.exists());
        self.cfg.recents.insert(0, p);
        self.cfg.recents.truncate(MAX_RECENTS);
        self.save_cfg();
    }

    /// Proyectos recientes que aún existen.
    pub fn recents(&self) -> Vec<PathBuf> {
        self.cfg.recents.iter().filter(|p| p.exists()).cloned().collect()
    }

    fn remove_recovery_file(&self) {
        // con una recuperación pendiente (aún sin decidir) el archivo se conserva
        if self.recovery.is_none() {
            let _ = std::fs::remove_file(recovery_file());
        }
    }

    /// Cada ~60 s, si hubo cambios, escribe una copia de recuperación (sin tocar el archivo real).
    fn autosave_tick(&mut self) {
        if self.home || self.recovery.is_some() || self.autosave_at.elapsed() < Duration::from_secs(AUTOSAVE_SECS) {
            return;
        }
        self.autosave_at = Instant::now();
        if self.autosave_ref.as_ref() == Some(&self.st) {
            return;
        }
        let rec = Recovery { project: self.st.clone(), project_file: self.project_file.clone(), project_dir: self.project_dir.clone() };
        let f = recovery_file();
        let ok = (|| {
            std::fs::create_dir_all(f.parent()?).ok()?;
            let tmp = f.with_extension("tmp");
            std::fs::write(&tmp, serde_json::to_string(&rec).ok()?).ok()?;
            std::fs::rename(&tmp, &f).ok()
        })();
        if ok.is_some() {
            self.autosave_ref = Some(rec.project);
        }
    }

    pub fn recover(&mut self) {
        let Some(r) = self.recovery.take() else { return };
        self.open_state(r.project, r.project_dir, r.project_file);
        // sigue sucio: el siguiente autoguardado vuelve a escribir la copia
        self.autosave_ref = None;
        self.toast_ok("Proyecto recuperado (aún sin guardar: usa Ctrl+S)");
    }

    pub fn discard_recovery(&mut self) {
        self.recovery = None;
        let _ = std::fs::remove_file(recovery_file());
    }

    pub fn save(&mut self) {
        match self.project_file.clone() {
            Some(f) => self.write_project(&f),
            None => self.save_as(),
        }
    }

    pub fn save_as(&mut self) {
        let mut dlg = rfd::FileDialog::new().set_title("Guardar proyecto").set_file_name("proyecto.json").add_filter("Proyecto Sampler", &["json"]);
        if let Some(d) = &self.project_dir {
            dlg = dlg.set_directory(d);
        }
        let Some(p) = dlg.save_file() else { return };
        self.save_to(p);
    }

    pub fn save_to(&mut self, mut p: PathBuf) {
        if p.extension().and_then(|e| e.to_str()) != Some("json") {
            p.set_extension("json");
        }
        let new_dir = p.parent().map(Path::to_path_buf).unwrap_or_default();
        if let Some(old) = self.project_dir.clone().filter(|o| *o != new_dir) {
            for a in &self.st.assets {
                let (src, dst) = (old.join(&a.file), new_dir.join(&a.file));
                if src.exists() && !dst.exists() {
                    if let Some(par) = dst.parent() {
                        let _ = std::fs::create_dir_all(par);
                    }
                    let _ = std::fs::copy(&src, &dst);
                }
            }
        }
        self.project_dir = Some(new_dir);
        self.write_project(&p);
    }

    fn write_project(&mut self, p: &Path) {
        match serde_json::to_string_pretty(&self.st).map_err(|e| e.to_string()).and_then(|s| std::fs::write(p, s).map_err(|e| e.to_string())) {
            Ok(()) => {
                self.project_file = Some(p.to_path_buf());
                self.autosave_ref = Some(self.st.clone());
                self.remove_recovery_file();
                self.add_recent(p);
                self.toast_ok(format!("Proyecto guardado: {}", p.display()));
            }
            Err(e) => self.toast_err(format!("No se pudo guardar: {e}")),
        }
    }

    pub fn open_dialog(&mut self) {
        if let Some(p) = rfd::FileDialog::new().set_title("Abrir proyecto").add_filter("Proyecto Sampler", &["json"]).pick_file() {
            self.load_project(&p);
        }
    }

    pub fn load_project(&mut self, p: &Path) {
        let res = std::fs::read_to_string(p).map_err(|e| e.to_string()).and_then(|s| serde_json::from_str::<Project>(&s).map_err(|e| e.to_string()));
        match res {
            Ok(proj) => {
                let dir = p.parent().map(Path::to_path_buf).unwrap_or_default();
                self.open_state(proj, Some(dir), Some(p.to_path_buf()));
                self.add_recent(p);
                self.toast_ok("Proyecto abierto");
            }
            Err(e) => {
                self.cfg.recents.retain(|r| r != p);
                self.toast_err(format!("No se pudo abrir el proyecto: {e}"));
            }
        }
    }

    fn open_state(&mut self, mut proj: Project, dir: Option<PathBuf>, file: Option<PathBuf>) {
        proj.sanitize();
        self.new_project();
        self.st = proj;
        self.committed = self.st.clone();
        self.autosave_ref = Some(self.st.clone());
        self.project_dir = dir.clone();
        self.project_file = file;
        self.home = false;
        if let Some(dir) = dir {
            let assets: Vec<(u64, String)> = self.st.assets.iter().map(|a| (a.id, a.file.clone())).collect();
            for (id, f) in assets {
                self.load_asset(id, dir.join(f));
            }
        }
    }

    pub fn export(&mut self) {
        self.export_range(None);
    }

    pub fn export_region(&mut self) {
        match self.st.region {
            Some(r) => self.export_range(Some(r)),
            None => self.toast("No hay región: pon la entrada con I y la salida con O"),
        }
    }

    fn export_range(&mut self, range: Option<(f64, f64)>) {
        if self.st.clips.is_empty() {
            self.toast("El timeline está vacío: no hay nada que exportar");
            return;
        }
        let Some(p) = rfd::FileDialog::new()
            .set_title("Exportar mezcla")
            .set_file_name("mezcla.wav")
            .add_filter("WAV", &["wav"])
            .add_filter("MP3", &["mp3"])
            .save_file()
        else {
            return;
        };
        self.export_to(p, range);
    }

    /// Exporta la mezcla (o la región) a `p` (sin diálogo).
    pub fn export_to(&mut self, mut p: PathBuf, range: Option<(f64, f64)>) {
        let items = self.export_items(range);
        let (min, max) = match range {
            Some((a, b)) => {
                let n = ((b - a) * SR as f64) as usize;
                (n, Some(n))
            }
            None => ((self.st.end_time() * SR as f64) as usize, None),
        };
        let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
        let res = if ext == "mp3" {
            let tmp = p.with_extension("tmp.wav");
            audio::write_wav_range(&tmp, items, min, max).and_then(|_| {
                let o = std::process::Command::new("ffmpeg")
                    .args(["-y", "-v", "error", "-i"])
                    .arg(&tmp)
                    .args(["-codec:a", "libmp3lame", "-q:a", "2"])
                    .arg(&p)
                    .output()
                    .map_err(|e| format!("ffmpeg no disponible: {e}"))?;
                let _ = std::fs::remove_file(&tmp);
                if o.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&o.stderr).to_string()) }
            })
        } else {
            if ext != "wav" {
                p.set_extension("wav");
            }
            audio::write_wav_range(&p, items, min, max).map(|_| ())
        };
        match res {
            Ok(()) => self.toast_ok(format!("Exportado: {}", p.display())),
            Err(e) => self.toast_err(format!("Error al exportar: {e}")),
        }
    }

    pub fn install_demucs(&mut self) {
        if self.installing {
            return;
        }
        self.installing = true;
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Installed(demucs::install()));
            ctx.request_repaint();
        });
        self.toast("Instalando Demucs (descarga grande, puede tardar varios minutos)…");
    }

    fn handle_messages(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            self.clamped_ref = None;
            self.fixed_ref = None;
            match m {
                Msg::Decoded { id, res } => match res {
                    Ok(d) => {
                        self.audio.insert(id, Arc::new(d));
                                }
                    Err(e) => {
                        let n = self.st.asset(id).map(|a| a.name.clone()).unwrap_or_default();
                        self.toast_err(format!("No se pudo decodificar «{n}»: {e}"));
                        self.failed.insert(id, e);
                    }
                },
                Msg::Worker(m) => match m {
                    WorkerMsg::Ready => {
                        if let Some(w) = &mut self.worker {
                            w.ready = true;
                        }
                    }
                    WorkerMsg::Progress { id, value } => {
                        if let Some(j) = self.jobs.iter_mut().find(|j| j.id == id) {
                            j.progress = value;
                            if value < 0.05 {
                                j.started = Instant::now();
                            }
                        }
                    }
                    WorkerMsg::Done { id, stems } => self.finish_separation(id, Ok(stems)),
                    WorkerMsg::Error { id, error } => self.finish_separation(id, Err(error)),
                    WorkerMsg::Fatal(e) => {
                        self.worker = None;
                        let ids: Vec<u64> = self.jobs.iter().map(|j| j.id).collect();
                        if ids.is_empty() {
                            self.toast_err(format!("Demucs: {e}"));
                        }
                        for id in ids {
                            self.finish_separation(id, Err(e.clone()));
                        }
                    }
                },
                Msg::Stretched { key, res } => match res {
                    Ok(d) => {
                        self.stretch_busy.remove(&key);
                        self.stretch.insert(key, Arc::new(d));
                    }
                    // queda en `stretch_busy`: no se reintenta y el clip suena con remuestreo simple
                    Err(e) => self.toast_err(format!("No se pudo cambiar la velocidad sin tono: {e}")),
                },
                Msg::LinkProgress(f) => {
                    if self.link_job.is_some() {
                        self.link_job = Some(f);
                    }
                }
                Msg::LinkDone(res) => {
                    self.link_job = None;
                    match res {
                        Ok(path) => {
                            if self.import_file(&path, Kind::Meme, None).is_some() {
                                self.toast_ok("✔ Descarga lista: ya está en Importados");
                            }
                        }
                        Err(e) => self.toast_err(format!("No se pudo descargar: {e}")),
                    }
                }
                Msg::Mcp { req, reply } => {
                    let r = self.mcp_call(&req.tool, &req.args);
                    let _ = reply.send(r);
                }
                Msg::Installed(res) => {
                    self.installing = false;
                    match res {
                        Ok(()) => {
                            self.toast_ok("✔ Demucs instalado");
                            if let Some(w) = &mut self.sep {
                                w.demucs_ok = demucs::available();
                            }
                        }
                        Err(e) => self.toast_err(format!("No se pudo instalar Demucs: {e}")),
                    }
                }
            }
        }
    }
}

impl App {
    /// Un cuadro de la interfaz (también lo ejecutan los tests sin ventana).
    pub fn ui_frame(&mut self, ctx: &egui::Context) {
        self.handle_messages();
        if let Some(rx) = &self.gestures {
            while let Ok(f) = rx.try_recv() {
                // un poco menos sensible que el gesto real
                self.pinch *= f.powf(0.7);
            }
        }
        if let Some(pos) = self.player.position() {
            if self.player.is(PlayMode::Timeline) {
                self.playhead = pos;
            }
            // mientras suena basta con ~30 cuadros por segundo (la mitad de trabajo que a 60 Hz)
            // (egui le resta al plazo la duración prevista de un cuadro: se compensa)
            let dt = ctx.input(|i| i.predicted_dt).clamp(0.0, 0.05);
            let frame = if self.eco() { PLAY_FRAME_ECO } else { PLAY_FRAME };
            ctx.request_repaint_after(frame + Duration::from_secs_f32(dt));
        }
        if let Some(e) = self.player.error.take() {
            self.toast_err(e);
        }
        if let Some(d) = self.player.idle_tick() {
            ctx.request_repaint_after(d);
        }
        // Demucs/PyTorch ocupa ~1 GB: se cierra solo tras 20 s sin usarse
        if self.worker.is_some() && self.jobs.is_empty() && self.sep.is_none() {
            let t = *self.worker_idle.get_or_insert_with(Instant::now);
            if t.elapsed() > Duration::from_secs(20) {
                self.worker = None;
                self.worker_idle = None;
            } else {
                ctx.request_repaint_after(Duration::from_secs(5));
            }
        } else {
            self.worker_idle = None;
        }
        if !self.jobs.is_empty() || self.installing || self.link_job.is_some() {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
        self.highlight.retain(|_, t| t.elapsed().as_secs_f32() < 5.0);
        if !self.highlight.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
        let title = format!(
            "Sampler — {}",
            self.project_file
                .as_ref()
                .and_then(|p| p.parent())
                .and_then(|p| p.file_name())
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "sin guardar".into())
        );
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }

        if self.home {
            self.menu_bar(ctx);
            self.welcome_ui(ctx);
            return;
        }
        self.fix_tracks();
        self.request_stretches(ctx);
        self.autosave_tick();
        ctx.request_repaint_after(Duration::from_secs(AUTOSAVE_SECS));
        self.handle_input(ctx);
        self.menu_bar(ctx);
        self.status_and_toasts(ctx);
        self.dock_ui(ctx);
        self.trim_window(ctx);
        self.mini_window(ctx);
        self.sep_window(ctx);
        self.link_window(ctx);
        self.info_windows(ctx);
        self.lib_drag_overlay(ctx);
        if ctx.input(|i| i.pointer.any_released()) {
            self.lib_drag = None;
        }
        if self.sel_clip.is_some_and(|id| self.st.clip(id).is_none()) || self.sel.iter().any(|id| self.st.clip(*id).is_none()) {
            let ids: BTreeSet<u64> = self.sel.iter().copied().filter(|id| self.st.clip(*id).is_some()).collect();
            self.sel = ids;
            self.sel_clip = self.sel_clip.filter(|id| self.st.clip(*id).is_some()).or(self.sel.iter().next().copied());
        }
        self.clamp_lengths();
        // cambios en vivo mientras suena (silenciar, mover, volumen…)
        if self.player.is(PlayMode::Timeline) && self.live_at.elapsed() >= Duration::from_millis(40) && (self.live.as_ref() != Some(&self.st) || self.audio.len() + self.stretch.len() != self.live_n) {
            let items = self.timeline_items();
            self.player.update_items(items);
            self.live = Some(self.st.clone());
            self.live_n = self.audio.len() + self.stretch.len();
            self.live_at = Instant::now();
        }
        self.commit_if_idle(ctx);
    }
}

#[path = "mcp.rs"]
pub mod mcp;

#[cfg(test)]
#[path = "app_tests.rs"]
mod tests;

thread_local! {
    static PROF: std::cell::RefCell<(Instant, HashMap<&'static str, (f64, u32)>)> = std::cell::RefCell::new((Instant::now(), HashMap::new()));
}
fn prof_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("SAMPLER_PROF").is_some())
}
pub fn prof_val(name: &'static str, ms: f64) {
    if !prof_on() {
        return;
    }
    PROF.with(|p| {
        let mut p = p.borrow_mut();
        let e = p.1.entry(name).or_insert((0.0, 0));
        e.0 += ms;
        e.1 += 1;
    });
}
/// Perfil de depuración (SAMPLER_PROF=1): suma el tiempo de una sección y lo imprime cada 2 s.
pub fn prof(name: &'static str, t0: Instant) {
    if !prof_on() {
        return;
    }
    let dt = t0.elapsed().as_secs_f64() * 1000.0;
    PROF.with(|p| {
        let mut p = p.borrow_mut();
        let e = p.1.entry(name).or_insert((0.0, 0));
        e.0 += dt;
        e.1 += 1;
        if p.0.elapsed().as_secs_f64() > 2.0 {
            let mut v: Vec<_> = p.1.iter().map(|(k, (t, n))| format!("{k} {:.2}ms/x{}", t / *n as f64, n)).collect();
            v.sort();
            eprintln!("PROF {}", v.join("  "));
            p.1.clear();
            p.0 = Instant::now();
        }
    });
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        let t0 = Instant::now();
        self.ui_frame(ctx);
        prof("update", t0);
        if let Some(c) = frame.info().cpu_usage {
            prof_val("cpu_usage(prev)", c as f64 * 1000.0);
        }
    }

    /// Desplazamiento más rápido; zoom con Ctrl + rueda un poco más suave.
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        for e in raw.events.iter_mut() {
            if let egui::Event::MouseWheel { delta, modifiers, .. } = e {
                *delta *= if modifiers.command || modifiers.ctrl { 0.6 } else { 2.2 };
            }
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save_layout();
        // salida limpia: ya no hace falta la copia de recuperación
        self.remove_recovery_file();
    }
}
