//! Control remoto por MCP.
//!
//! * `App::mcp_call`: despachador de herramientas (sin transporte; lo usan los tests).
//! * `serve`: socket Unix dentro de la GUI (JSON por líneas: `{"tool","args"}` -> `{"ok"}` / `{"err"}`).
//! * `run_bridge`: `sampler --mcp`, servidor MCP por stdio (JSON-RPC) que reenvía al socket de la GUI.
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use super::*;

/// Petición recibida por el socket.
pub struct McpReq {
    pub tool: String,
    pub args: Value,
}

pub type Handler = Arc<dyn Fn(McpReq) -> Result<Value, String> + Send + Sync>;

// ====================================================================== argumentos

fn opt_f(a: &Value, k: &str) -> Result<Option<f64>, String> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_f64().filter(|x| x.is_finite()).map(Some).ok_or_else(|| format!("«{k}» debe ser un número")),
    }
}
fn req_f(a: &Value, k: &str) -> Result<f64, String> {
    opt_f(a, k)?.ok_or_else(|| format!("falta «{k}»"))
}
fn opt_u(a: &Value, k: &str) -> Result<Option<u64>, String> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_u64().map(Some).ok_or_else(|| format!("«{k}» debe ser un entero positivo")),
    }
}
fn req_u(a: &Value, k: &str) -> Result<u64, String> {
    opt_u(a, k)?.ok_or_else(|| format!("falta «{k}»"))
}
fn opt_b(a: &Value, k: &str) -> Result<Option<bool>, String> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_bool().map(Some).ok_or_else(|| format!("«{k}» debe ser verdadero o falso")),
    }
}
fn opt_s<'a>(a: &'a Value, k: &str) -> Result<Option<&'a str>, String> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_str().map(Some).ok_or_else(|| format!("«{k}» debe ser texto")),
    }
}
fn req_s<'a>(a: &'a Value, k: &str) -> Result<&'a str, String> {
    opt_s(a, k)?.ok_or_else(|| format!("falta «{k}»"))
}
fn to_json<T: serde::Serialize>(v: &T) -> Result<Value, String> {
    serde_json::to_value(v).map_err(|e| e.to_string())
}

// ====================================================================== despachador

impl App {
    /// Ejecuta una herramienta en el hilo de la interfaz. Nunca entra en pánico hacia fuera.
    pub fn mcp_call(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        let empty = json!({});
        let args = match args {
            Value::Null => &empty,
            Value::Object(_) => args,
            _ => return Err("los argumentos deben ser un objeto JSON".into()),
        };
        // cierra lo pendiente de la interfaz: cada herramienta es su propio paso de deshacer
        self.commit_now();
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.mcp_dispatch(name, args)));
        self.commit_now();
        r.unwrap_or_else(|_| Err("error interno al ejecutar la herramienta".into()))
    }

    fn mcp_err_since(&self, n: usize) -> Option<String> {
        self.toasts.iter().skip(n).find(|t| t.color == RED).map(|t| t.text.clone())
    }

    fn mcp_clip(&self, a: &Value) -> Result<u64, String> {
        let id = req_u(a, "id")?;
        self.st.clip(id).map(|_| id).ok_or_else(|| format!("no existe el clip {id}"))
    }

    fn mcp_track(&self, a: &Value) -> Result<Option<u64>, String> {
        match opt_u(a, "track")? {
            Some(t) if self.st.track_index(t).is_none() => Err(format!("no existe la pista {t}")),
            t => Ok(t),
        }
    }

    fn mcp_dispatch(&mut self, name: &str, a: &Value) -> Result<Value, String> {
        let toasts0 = self.toasts.len();
        match name {
            "get_state" => {
                let ready: Map<String, Value> = self.st.assets.iter().map(|x| (x.id.to_string(), json!(self.audio.contains_key(&x.id)))).collect();
                let failed: Map<String, Value> = self.failed.iter().map(|(k, v)| (k.to_string(), json!(v))).collect();
                let recent: Vec<&str> = self.toasts.iter().rev().take(5).map(|t| t.text.as_str()).collect();
                Ok(json!({
                    "project": to_json(&self.st)?,
                    "playhead": self.playhead,
                    "playing": self.player.is(PlayMode::Timeline),
                    "project_file": self.project_file.as_ref().map(|p| p.display().to_string()),
                    "selected": self.selected_ids(),
                    "assets_ready": ready,
                    "assets_failed": failed,
                    "can_undo": !self.undo.is_empty() || self.st != self.committed,
                    "can_redo": !self.redo.is_empty(),
                    "messages": recent,
                }))
            }
            "new_project" => {
                self.start_new();
                Ok(json!({"tracks": self.st.tracks.len()}))
            }
            "open_project" => {
                let p = PathBuf::from(req_s(a, "path")?);
                if !p.is_file() {
                    return Err(format!("no existe el archivo {}", p.display()));
                }
                self.load_project(&p);
                if self.project_file.as_deref() != Some(p.as_path()) {
                    return Err(self.mcp_err_since(toasts0).unwrap_or_else(|| "no se pudo abrir el proyecto".into()));
                }
                Ok(json!({"path": p.display().to_string(), "clips": self.st.clips.len(), "assets": self.st.assets.len()}))
            }
            "save_project" => {
                let target = match opt_s(a, "path")? {
                    Some(p) => {
                        let mut p = PathBuf::from(p);
                        if p.extension().and_then(|e| e.to_str()) != Some("json") {
                            p.set_extension("json");
                        }
                        p
                    }
                    None => self.project_file.clone().ok_or("el proyecto no tiene archivo: indica «path»")?,
                };
                if let Some(d) = target.parent().filter(|d| !d.as_os_str().is_empty()) {
                    std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
                }
                self.save_to(target.clone());
                if self.project_file.as_deref() != Some(target.as_path()) || !target.is_file() {
                    return Err(self.mcp_err_since(toasts0).unwrap_or_else(|| "no se pudo guardar".into()));
                }
                Ok(json!({"path": target.display().to_string()}))
            }
            "import_file" => {
                let p = PathBuf::from(req_s(a, "path")?);
                if !p.is_file() {
                    return Err(format!("no existe el archivo {}", p.display()));
                }
                let kind = match opt_s(a, "kind")?.map(str::to_lowercase).as_deref() {
                    None | Some("meme") => Kind::Meme,
                    Some("voice") | Some("voz") => Kind::Voice,
                    Some("instrumental") => Kind::Instrumental,
                    Some(k) => return Err(format!("kind inválido «{k}»: voice, instrumental o meme")),
                };
                let id = self.import_file(&p, kind, None).ok_or_else(|| self.mcp_err_since(toasts0).unwrap_or_else(|| "no se pudo importar".into()))?;
                Ok(json!({"asset": id, "nota": "se decodifica en segundo plano; espera assets_ready en get_state antes de add_clip"}))
            }
            "add_clip" => {
                let asset = req_u(a, "asset")?;
                if self.st.asset(asset).is_none() {
                    return Err(format!("no existe el asset {asset}"));
                }
                if let Some(e) = self.failed.get(&asset) {
                    return Err(format!("el asset {asset} no se pudo decodificar: {e}"));
                }
                if !self.audio.contains_key(&asset) {
                    return Err(format!("el asset {asset} aún se está cargando; reintenta en un momento"));
                }
                let track = self.mcp_track(a)?;
                let start = opt_f(a, "start")?.unwrap_or(self.playhead);
                if start < 0.0 {
                    return Err("«start» no puede ser negativo".into());
                }
                let n = self.st.clips.len();
                self.clear_sel();
                self.add_to_timeline(asset, track, start);
                let id = self.sel_clip.filter(|_| self.st.clips.len() == n + 1).ok_or("no se pudo añadir el clip")?;
                Ok(json!({"id": id, "clip": to_json(&self.st.clip(id))?}))
            }
            "move_clip" => {
                let id = self.mcp_clip(a)?;
                let start = req_f(a, "start")?;
                if start < 0.0 {
                    return Err("«start» no puede ser negativo".into());
                }
                let track = self.mcp_track(a)?;
                let c = self.st.clip_mut(id).ok_or("clip inexistente")?;
                c.start = start;
                if let Some(t) = track {
                    c.track = t;
                }
                Ok(to_json(&self.st.clip(id))?)
            }
            "trim_clip" => {
                let id = self.mcp_clip(a)?;
                let (ns, ne) = (opt_f(a, "start")?, opt_f(a, "end")?);
                if ns.is_none() && ne.is_none() {
                    return Err("indica «start» y/o «end»".into());
                }
                let c = self.st.clip(id).cloned().ok_or("clip inexistente")?;
                let (mut start, mut offset, mut end) = (c.start, c.offset, c.end());
                if let Some(s) = ns {
                    if s < 0.0 {
                        return Err("«start» no puede ser negativo".into());
                    }
                    offset += (s - c.start) * c.fx.ratio();
                    if offset < -1e-6 {
                        return Err("el inicio queda antes del comienzo del archivo".into());
                    }
                    offset = offset.max(0.0);
                    start = s;
                }
                if let Some(e) = ne {
                    end = e;
                }
                if end < start + 0.05 {
                    return Err("el clip resultante dura menos de 0.05 s".into());
                }
                let c = self.st.clip_mut(id).ok_or("clip inexistente")?;
                c.start = start;
                c.offset = offset;
                c.length = end - start;
                self.clamp_lengths_now();
                Ok(to_json(&self.st.clip(id))?)
            }
            "split_clip" => {
                let id = self.mcp_clip(a)?;
                let at = opt_f(a, "at")?.unwrap_or(self.playhead);
                let c = self.st.clip(id).ok_or("clip inexistente")?;
                if !(at > c.start + 0.01 && at < c.end() - 0.01) {
                    return Err(format!("«at» ({at:.3}) debe estar dentro del clip ({:.3} – {:.3})", c.start, c.end()));
                }
                let (old_ph, n) = (self.playhead, self.st.clips.len());
                self.select_only(id);
                self.playhead = at;
                self.split_clip();
                self.playhead = old_ph;
                if self.st.clips.len() != n + 1 {
                    return Err("no se pudo dividir el clip".into());
                }
                Ok(json!({"left": id, "right": self.sel_clip}))
            }
            "delete_clip" => {
                let id = self.mcp_clip(a)?;
                let ripple = opt_b(a, "ripple")?.unwrap_or(false);
                self.select_only(id);
                if ripple {
                    self.ripple_delete();
                } else {
                    self.delete_clip();
                }
                self.clear_sel();
                Ok(json!({"deleted": id, "ripple": ripple}))
            }
            "set_fx" => {
                let id = self.mcp_clip(a)?;
                let g = |k: &str| opt_f(a, k).map(|v| v.map(|x| x as f32));
                let (vol, pitch, tempo, rev, fi, fo) = (g("volume")?, g("pitch")?, g("tempo")?, g("reverb")?, g("fade_in")?, g("fade_out")?);
                let c = self.st.clip_mut(id).ok_or("clip inexistente")?;
                let f = &mut c.fx;
                f.volume = vol.unwrap_or(f.volume);
                f.pitch = pitch.unwrap_or(f.pitch);
                f.tempo = tempo.unwrap_or(f.tempo);
                f.reverb = rev.unwrap_or(f.reverb);
                f.fade_in = fi.unwrap_or(f.fade_in);
                f.fade_out = fo.unwrap_or(f.fade_out);
                self.st.sanitize();
                Ok(to_json(&self.st.clip(id).map(|c| &c.fx))?)
            }
            "set_track" => {
                let id = req_u(a, "id")?;
                let gain = opt_f(a, "gain")?;
                let (solo, muted) = (opt_b(a, "solo")?, opt_b(a, "muted")?);
                let t = self.st.tracks.iter_mut().find(|t| t.id == id).ok_or_else(|| format!("no existe la pista {id}"))?;
                t.gain = gain.map(|g| g as f32).unwrap_or(t.gain);
                t.solo = solo.unwrap_or(t.solo);
                t.muted = muted.unwrap_or(t.muted);
                self.st.sanitize();
                Ok(to_json(&self.st.tracks.iter().find(|t| t.id == id))?)
            }
            "add_track" => {
                let id = self.st.add_track();
                Ok(json!({"id": id}))
            }
            "set_region" => {
                let (i, o) = (req_f(a, "in")?, req_f(a, "out")?);
                if i < 0.0 || o <= i {
                    return Err("la región necesita 0 <= in < out".into());
                }
                self.st.region = Some((i, o));
                Ok(json!({"in": i, "out": o}))
            }
            "clear_region" => {
                self.clear_region();
                Ok(json!({}))
            }
            "set_playhead" => {
                let t = req_f(a, "t")?;
                if t < 0.0 {
                    return Err("«t» no puede ser negativo".into());
                }
                let was = self.player.is(PlayMode::Timeline);
                self.player.stop();
                self.playhead = t;
                if was {
                    self.toggle_play();
                }
                Ok(json!({"playhead": t, "playing": was}))
            }
            "play" | "pause" | "toggle_play" => {
                let playing = self.player.is(PlayMode::Timeline);
                let want = match name {
                    "play" => true,
                    "pause" => false,
                    _ => !playing,
                };
                if want && !playing {
                    self.toggle_play();
                } else if !want && playing {
                    if let Some(p) = self.player.peek() {
                        self.playhead = p;
                    }
                    self.player.stop();
                }
                Ok(json!({"playing": self.player.is(PlayMode::Timeline), "playhead": self.playhead}))
            }
            "undo" => {
                if self.undo.is_empty() {
                    return Err("nada que deshacer".into());
                }
                self.undo();
                Ok(json!({"clips": self.st.clips.len()}))
            }
            "redo" => {
                if self.redo.is_empty() {
                    return Err("nada que rehacer".into());
                }
                self.redo();
                Ok(json!({"clips": self.st.clips.len()}))
            }
            "export_audio" => {
                let region = opt_b(a, "region")?.unwrap_or(false);
                let range = if region { Some(self.st.region.ok_or("no hay región: usa set_region")?) } else { None };
                if self.st.clips.is_empty() {
                    return Err("el timeline está vacío: no hay nada que exportar".into());
                }
                let mut p = PathBuf::from(req_s(a, "path")?);
                if let Some(d) = p.parent().filter(|d| !d.as_os_str().is_empty()) {
                    std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
                }
                if p.extension().and_then(|e| e.to_str()).map(str::to_lowercase).as_deref() != Some("mp3") {
                    p.set_extension("wav");
                }
                let _ = std::fs::remove_file(&p);
                self.export_to(p.clone(), range);
                if let Some(e) = self.mcp_err_since(toasts0) {
                    return Err(e);
                }
                if !p.is_file() {
                    return Err("no se creó el archivo".into());
                }
                Ok(json!({"path": p.display().to_string()}))
            }
            _ => Err(format!("herramienta desconocida: {name}")),
        }
    }

    /// Abre el socket de control (si no hay ya otro Sampler escuchando).
    pub fn start_mcp_server(&self) {
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        let h: Handler = Arc::new(move |req| {
            let (rtx, rrx) = mpsc::channel();
            tx.send(Msg::Mcp { req, reply: rtx }).map_err(|_| "la aplicación se está cerrando".to_string())?;
            ctx.request_repaint();
            rrx.recv_timeout(Duration::from_secs(10)).map_err(|_| "tiempo agotado (10 s): la interfaz no respondió".to_string())?
        });
        if let Err(e) = serve(&sock_path(), h) {
            eprintln!("MCP: socket no disponible: {e}");
        }
    }
}

// ====================================================================== socket (lado GUI)

/// `$SAMPLER_SOCK`, si no `$XDG_RUNTIME_DIR/sampler.sock`, si no `/tmp/sampler-<uid>.sock`.
pub fn sock_path() -> PathBuf {
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(p) = var("SAMPLER_SOCK") {
        return p;
    }
    if let Some(d) = var("XDG_RUNTIME_DIR").filter(|d| d.is_absolute()) {
        return d.join("sampler.sock");
    }
    // SAFETY: getuid no tiene precondiciones.
    PathBuf::from(format!("/tmp/sampler-{}.sock", unsafe { libc::getuid() }))
}

fn reply_line(r: Result<Value, String>) -> String {
    match r {
        Ok(v) => json!({"ok": v}),
        Err(e) => json!({"err": e}),
    }
    .to_string()
}

fn handle_conn(s: UnixStream, h: Handler) {
    let Ok(w) = s.try_clone() else { return };
    let mut w = w;
    for line in BufReader::new(s).lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let r = match serde_json::from_str::<Value>(&line) {
            Ok(v) => match v.get("tool").and_then(Value::as_str) {
                Some(t) => h(McpReq { tool: t.to_string(), args: v.get("args").cloned().unwrap_or(Value::Null) }),
                None => Err("falta «tool»".into()),
            },
            Err(e) => Err(format!("JSON inválido: {e}")),
        };
        if writeln!(w, "{}", reply_line(r)).and_then(|_| w.flush()).is_err() {
            break;
        }
    }
}

/// Escucha en `path` (modo 0600) y atiende cada conexión en su hilo con `h`.
pub fn serve(path: &Path, h: Handler) -> std::io::Result<()> {
    if UnixStream::connect(path).is_ok() {
        return Err(std::io::Error::new(std::io::ErrorKind::AddrInUse, "ya hay un Sampler escuchando"));
    }
    let _ = std::fs::remove_file(path);
    let l = UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    std::thread::Builder::new().name("mcp-socket".into()).spawn(move || {
        for s in l.incoming().flatten() {
            let h = h.clone();
            std::thread::spawn(move || handle_conn(s, h));
        }
    })?;
    Ok(())
}

// ====================================================================== puente stdio (--mcp)

fn spawn_gui() -> Result<(), String> {
    // dentro de un AppImage current_exe() es el punto de montaje temporal: se usa el .AppImage
    let exe = std::env::var_os("APPIMAGE").filter(|v| !v.is_empty()).map(PathBuf::from).map(Ok).unwrap_or_else(std::env::current_exe).map_err(|e| e.to_string())?;
    let mut child = std::process::Command::new(exe)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|e| format!("no se pudo iniciar Sampler: {e}"))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Hace una llamada al socket en `path`. Con `spawn`, inicia la GUI si no hay nadie escuchando.
pub fn socket_call_at(path: &Path, tool: &str, args: &Value, spawn: bool) -> Result<Value, String> {
    let mut s = match UnixStream::connect(path) {
        Ok(s) => s,
        Err(e) if !spawn => return Err(format!("Sampler no está en ejecución ({e})")),
        Err(_) => {
            spawn_gui()?;
            let t0 = Instant::now();
            loop {
                match UnixStream::connect(path) {
                    Ok(s) => break s,
                    Err(_) if t0.elapsed() < Duration::from_secs(15) => std::thread::sleep(Duration::from_millis(200)),
                    Err(_) => return Err("Sampler no respondió en 15 s tras iniciarlo".into()),
                }
            }
        }
    };
    let _ = s.set_read_timeout(Some(Duration::from_secs(30)));
    let req = json!({"tool": tool, "args": args});
    writeln!(s, "{req}").and_then(|_| s.flush()).map_err(|e| e.to_string())?;
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line).map_err(|e| format!("sin respuesta de Sampler: {e}"))?;
    let v: Value = serde_json::from_str(&line).map_err(|_| "respuesta inválida de Sampler".to_string())?;
    match v.get("err") {
        Some(e) => Err(e.as_str().map(str::to_string).unwrap_or_else(|| e.to_string())),
        None => Ok(v.get("ok").cloned().unwrap_or(Value::Null)),
    }
}

fn socket_call(tool: &str, args: &Value) -> Result<Value, String> {
    socket_call_at(&sock_path(), tool, args, !cfg!(test))
}

/// `sampler --mcp`: servidor MCP por stdio. Solo escribe JSON-RPC en stdout.
pub fn run_bridge() {
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    bridge_loop(stdin.lock(), &mut out, &socket_call);
}

type CallFn<'a> = &'a dyn Fn(&str, &Value) -> Result<Value, String>;

pub fn bridge_loop(input: impl BufRead, out: &mut impl Write, call: CallFn) {
    for line in input.lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let resp = match serde_json::from_str::<Value>(&line) {
            Ok(msg) => handle_rpc(&msg, call),
            Err(e) => Some(rpc_err(Value::Null, -32700, &format!("JSON inválido: {e}"))),
        };
        if let Some(r) = resp {
            if writeln!(out, "{r}").and_then(|_| out.flush()).is_err() {
                break;
            }
        }
    }
}

fn rpc_err(id: Value, code: i32, msg: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": msg}})
}

fn handle_rpc(msg: &Value, call: CallFn) -> Option<Value> {
    let method = msg.get("method").and_then(Value::as_str)?;
    // sin «id» es una notificación: nunca se responde
    let id = msg.get("id")?.clone();
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    let ok = |r: Value| Some(json!({"jsonrpc": "2.0", "id": id, "result": r}));
    match method {
        "initialize" => {
            let pv = params.get("protocolVersion").and_then(Value::as_str).unwrap_or("2024-11-05");
            ok(json!({"protocolVersion": pv, "capabilities": {"tools": {}}, "serverInfo": {"name": "sampler", "version": env!("CARGO_PKG_VERSION")}}))
        }
        "ping" => ok(json!({})),
        "tools/list" => ok(json!({"tools": tool_defs()})),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return Some(rpc_err(id, -32602, "falta «name»"));
            };
            let args = params.get("arguments").cloned().filter(|v| !v.is_null()).unwrap_or_else(|| json!({}));
            let known = tool_defs().iter().any(|t| t["name"] == name);
            let r = if known { call(name, &args) } else { Err(format!("herramienta desconocida: {name}")) };
            let (text, is_err) = match r {
                Ok(v) => (v.to_string(), false),
                Err(e) => (e, true),
            };
            let mut res = json!({"content": [{"type": "text", "text": text}]});
            if is_err {
                res["isError"] = json!(true);
            }
            ok(res)
        }
        m => Some(rpc_err(id, -32601, &format!("método no encontrado: {m}"))),
    }
}

// ====================================================================== definición de herramientas

fn tool(name: &str, desc: &str, props: Value, req: &[&str]) -> Value {
    json!({"name": name, "description": desc, "inputSchema": {"type": "object", "properties": props, "required": req}})
}
fn num(d: &str) -> Value {
    json!({"type": "number", "description": d})
}
fn int(d: &str) -> Value {
    json!({"type": "integer", "description": d})
}
fn txt(d: &str) -> Value {
    json!({"type": "string", "description": d})
}
fn boo(d: &str) -> Value {
    json!({"type": "boolean", "description": d})
}

pub fn tool_defs() -> Vec<Value> {
    let id_clip = || int("id del clip");
    vec![
        tool("get_state", "Devuelve el proyecto completo (pistas, clips, assets, región…), el cabezal, si suena y los últimos mensajes.", json!({}), &[]),
        tool("new_project", "Crea un proyecto nuevo y vacío (descarta el actual sin guardar).", json!({}), &[]),
        tool("open_project", "Abre un proyecto .json guardado.", json!({"path": txt("ruta del proyecto")}), &["path"]),
        tool("save_project", "Guarda el proyecto; sin «path» usa el archivo actual.", json!({"path": txt("ruta .json de destino")}), &[]),
        tool("import_file", "Importa un audio (o el sonido de un video) a la biblioteca. Se decodifica en segundo plano: espera a que assets_ready lo marque antes de add_clip.", json!({"path": txt("ruta del archivo"), "kind": {"type": "string", "enum": ["voice", "instrumental", "meme"], "description": "categoría (por defecto meme)"}}), &["path"]),
        tool("add_clip", "Pone un asset de la biblioteca en el timeline.", json!({"asset": int("id del asset"), "track": int("id de la pista (opcional)"), "start": num("segundo de inicio (por defecto el cabezal)")}), &["asset"]),
        tool("move_clip", "Mueve un clip en el tiempo y, opcionalmente, a otra pista.", json!({"id": id_clip(), "start": num("nuevo inicio (s)"), "track": int("id de la pista destino")}), &["id", "start"]),
        tool("trim_clip", "Recorta un clip: «start» y «end» son tiempos del timeline (s).", json!({"id": id_clip(), "start": num("nuevo inicio (s)"), "end": num("nuevo final (s)")}), &["id"]),
        tool("split_clip", "Divide un clip en dos en el instante «at».", json!({"id": id_clip(), "at": num("tiempo del timeline (por defecto el cabezal)")}), &["id"]),
        tool("delete_clip", "Borra un clip; con ripple cierra el hueco en su pista.", json!({"id": id_clip(), "ripple": boo("cerrar el hueco")}), &["id"]),
        tool(
            "set_fx",
            "Efectos de un clip: volumen 0-2, tono -12..12 semitonos, velocidad 0.5-2, reverb 0-1, fundidos en segundos.",
            json!({"id": id_clip(), "volume": num("0-2"), "pitch": num("semitonos"), "tempo": num("0.5-2"), "reverb": num("0-1"), "fade_in": num("s"), "fade_out": num("s")}),
            &["id"],
        ),
        tool(
            "set_track",
            "Ajustes de una pista.",
            json!({"id": int("id de la pista"), "gain": num("ganancia 0-2"), "solo": boo("solo"), "muted": boo("silenciada")}),
            &["id"],
        ),
        tool("add_track", "Añade una pista al final.", json!({}), &[]),
        tool("set_region", "Marca la región de exportación (entrada y salida, en segundos).", json!({"in": num("entrada (s)"), "out": num("salida (s)")}), &["in", "out"]),
        tool("clear_region", "Quita la región de exportación.", json!({}), &[]),
        tool("set_playhead", "Mueve el cabezal (si suena, sigue sonando desde ahí).", json!({"t": num("segundos")}), &["t"]),
        tool("play", "Empieza a reproducir el timeline desde el cabezal.", json!({}), &[]),
        tool("pause", "Pausa la reproducción.", json!({}), &[]),
        tool("toggle_play", "Alterna reproducir / pausar.", json!({}), &[]),
        tool("undo", "Deshace el último cambio.", json!({}), &[]),
        tool("redo", "Rehace el último cambio deshecho.", json!({}), &[]),
        tool("export_audio", "Exporta la mezcla a WAV o MP3 (síncrono).", json!({"path": txt("ruta de salida .wav o .mp3"), "region": boo("solo la región")}), &["path"]),
    ]
}

// ====================================================================== pruebas (sin App)

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join("sampler-qa-mcp");
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join(format!("{}-{name}.sock", std::process::id()));
        let _ = std::fs::remove_file(&p);
        p
    }

    fn fake() -> Handler {
        Arc::new(|r| match r.tool.as_str() {
            "echo" => Ok(r.args),
            "boom" => Err("falló".into()),
            _ => Err(format!("herramienta desconocida: {}", r.tool)),
        })
    }

    #[test]
    fn socket_round_trip() {
        let p = tmp("rt");
        serve(&p, fake()).unwrap();
        assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(socket_call_at(&p, "echo", &json!({"a": 1}), false).unwrap(), json!({"a": 1}));
        assert_eq!(socket_call_at(&p, "boom", &json!({}), false).unwrap_err(), "falló");
        assert!(socket_call_at(&p, "nada", &json!({}), false).unwrap_err().contains("desconocida"));
        // línea inválida: responde err y la conexión sigue viva
        let mut s = UnixStream::connect(&p).unwrap();
        writeln!(s, "esto no es json").unwrap();
        writeln!(s, "{}", json!({"tool": "echo", "args": {"x": 2}})).unwrap();
        let mut r = BufReader::new(s);
        let (mut l1, mut l2) = (String::new(), String::new());
        r.read_line(&mut l1).unwrap();
        r.read_line(&mut l2).unwrap();
        assert!(serde_json::from_str::<Value>(&l1).unwrap()["err"].as_str().unwrap().contains("JSON"));
        assert_eq!(serde_json::from_str::<Value>(&l2).unwrap(), json!({"ok": {"x": 2}}));
        // un segundo servidor no le quita el socket al primero
        assert!(serve(&p, fake()).is_err());
        assert!(socket_call_at(&p, "echo", &json!(1), false).is_ok());
    }

    #[test]
    fn stale_socket_is_replaced_and_no_gui_is_an_error() {
        let p = tmp("stale");
        drop(UnixListener::bind(&p).unwrap()); // archivo de socket sin nadie escuchando
        assert!(socket_call_at(&p, "echo", &json!({}), false).is_err());
        serve(&p, fake()).unwrap();
        assert!(socket_call_at(&p, "echo", &json!({}), false).is_ok());
    }

    fn rpc(call: CallFn, lines: &[Value]) -> Vec<Value> {
        let input: String = lines.iter().map(|l| format!("{l}\n")).collect();
        let mut out = Vec::new();
        bridge_loop(input.as_bytes(), &mut out, call);
        String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    #[test]
    fn bridge_jsonrpc_over_fake_socket() {
        let p = tmp("bridge");
        serve(&p, fake()).unwrap();
        let call = |t: &str, a: &Value| socket_call_at(&p, t, a, false);
        let r = rpc(
            &call,
            &[
                json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26"}}),
                json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
                json!({"jsonrpc": "2.0", "id": 2, "method": "ping"}),
                json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list"}),
                json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "get_state", "arguments": {}}}),
                json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": "inventada"}}),
                json!({"jsonrpc": "2.0", "id": 6, "method": "otra/cosa"}),
            ],
        );
        // la notificación no produce respuesta
        assert_eq!(r.len(), 6);
        assert_eq!(r[0]["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(r[0]["result"]["serverInfo"]["name"], "sampler");
        assert_eq!(r[0]["result"]["capabilities"], json!({"tools": {}}));
        assert_eq!(r[1]["result"], json!({}));
        let tools = r[2]["result"]["tools"].as_array().unwrap();
        assert!(tools.len() >= 20);
        assert!(tools.iter().all(|t| t["description"].is_string() && t["inputSchema"]["type"] == "object"));
        // get_state no existe en el socket falso: llega como error de herramienta
        assert_eq!(r[3]["result"]["isError"], true);
        assert!(r[3]["result"]["content"][0]["text"].as_str().unwrap().contains("desconocida"));
        assert_eq!(r[4]["result"]["isError"], true);
        assert_eq!(r[5]["error"]["code"], -32601);
    }

    #[test]
    fn bridge_forwards_ok_results_and_survives_garbage() {
        let call = |t: &str, a: &Value| if t == "get_state" { Ok(json!({"eco": a})) } else { Err("x".into()) };
        let r = rpc(&call, &[json!({"jsonrpc": "2.0", "id": 9, "method": "tools/call", "params": {"name": "get_state", "arguments": {"k": 1}}})]);
        assert!(r[0]["result"].get("isError").is_none());
        let t: Value = serde_json::from_str(r[0]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(t, json!({"eco": {"k": 1}}));
        let mut out = Vec::new();
        bridge_loop("basura\n\n{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n".as_bytes(), &mut out, &call);
        let ls: Vec<Value> = String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(ls[0]["error"]["code"], -32700);
        assert_eq!(ls[1]["result"], json!({}));
    }

    #[test]
    fn bridge_without_gui_reports_error_instead_of_hanging() {
        let p = tmp("nogui");
        let call = |t: &str, a: &Value| socket_call_at(&p, t, a, false);
        let r = rpc(&call, &[json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "get_state"}})]);
        assert_eq!(r[0]["result"]["isError"], true);
    }
}
