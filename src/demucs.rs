//! Separación de voz y música con Demucs: un proceso de Python persistente
//! (modelo cargado una sola vez) que recibe trabajos por stdin.
use crate::audio::Background;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};

const WORKER_PY: &str = include_str!("../python/sep_worker.py");

fn data_dir() -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into())).join(".local/share"));
    base.join("sampler")
}
fn venv_dir() -> PathBuf {
    data_dir().join("demucs-venv")
}

/// Python a usar: $SAMPLER_PYTHON, el venv propio del programa o python3.
pub fn python() -> PathBuf {
    if let Ok(p) = std::env::var("SAMPLER_PYTHON") {
        return p.into();
    }
    let v = venv_dir().join(if cfg!(windows) { "Scripts/python.exe" } else { "bin/python" });
    if v.exists() { v } else { PathBuf::from(if cfg!(windows) { "python" } else { "python3" }) }
}

pub fn available() -> bool {
    Command::new(python())
        .args(["-c", "import importlib.util,sys; sys.exit(0 if importlib.util.find_spec('demucs') and importlib.util.find_spec('soundfile') else 1)"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn tail(s: &str) -> String {
    let lines: Vec<&str> = s.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(4)..].join("\n")
}

/// Crea un entorno virtual propio e instala demucs (PyTorch solo CPU).
pub fn install() -> Result<(), String> {
    let sys_py = if cfg!(windows) { "python" } else { "python3" };
    let o = Command::new(sys_py).args(["-m", "venv"]).arg(venv_dir()).output().map_err(|e| e.to_string())?;
    if !o.status.success() {
        return Err(tail(&String::from_utf8_lossy(&o.stderr)));
    }
    let py = python();
    let pip = |args: &[&str]| -> Result<(), String> {
        let o = Command::new(&py)
            .args(["-m", "pip", "install", "-q"])
            .args(args)
            .env("CMAKE_POLICY_VERSION_MINIMUM", "3.5")
            .output()
            .map_err(|e| e.to_string())?;
        if o.status.success() { Ok(()) } else { Err(tail(&String::from_utf8_lossy(&o.stderr))) }
    };
    pip(&["--upgrade", "pip"])?;
    pip(&["--index-url", "https://download.pytorch.org/whl/cpu", "torch", "torchaudio"])?;
    // demucs 4.0.1 no necesita sphn (que no compila en Python muy nuevo)
    pip(&["demucs==4.0.1", "soundfile"])
}

pub enum WorkerMsg {
    Ready,
    Progress { id: u64, value: f32 },
    Done { id: u64, stems: Vec<(String, PathBuf)> },
    Error { id: u64, error: String },
    Fatal(String),
}

pub struct Worker {
    child: Child,
    stdin: ChildStdin,
    pub ready: bool,
}

impl Worker {
    pub fn spawn(on_msg: impl Fn(WorkerMsg) + Send + 'static) -> Result<Worker, String> {
        let dir = data_dir();
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let script = dir.join("sep_worker.py");
        std::fs::write(&script, WORKER_PY).map_err(|e| e.to_string())?;
        let mut child = Command::new(python())
            .background()
            .arg("-I")
            .arg(&script)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("no se pudo ejecutar Python: {e}"))?;
        let stdin = child.stdin.take().ok_or("sin stdin")?;
        let stdout = child.stdout.take().ok_or("sin stdout")?;
        let stderr = child.stderr.take().ok_or("sin stderr")?;
        let err_log = Arc::new(Mutex::new(String::new()));
        let el = err_log.clone();
        std::thread::spawn(move || {
            for l in BufReader::new(stderr).lines().map_while(Result::ok) {
                let mut g = el.lock().unwrap();
                g.push_str(&l);
                g.push('\n');
                if g.len() > 8000 {
                    let cut = g.len() - 4000;
                    g.drain(..cut);
                }
            }
        });
        std::thread::spawn(move || {
            for l in BufReader::new(stdout).lines().map_while(Result::ok) {
                let Ok(v) = serde_json::from_str::<serde_json::Value>(&l) else { continue };
                let id = v["id"].as_u64().unwrap_or(0);
                let m = match v["type"].as_str() {
                    Some("ready") => WorkerMsg::Ready,
                    Some("progress") => WorkerMsg::Progress { id, value: v["value"].as_f64().unwrap_or(0.0) as f32 },
                    Some("done") => WorkerMsg::Done {
                        id,
                        stems: v["stems"]
                            .as_array()
                            .map(|a| {
                                a.iter()
                                    .filter_map(|s| Some((s[0].as_str()?.to_string(), PathBuf::from(s[1].as_str()?))))
                                    .collect()
                            })
                            .unwrap_or_default(),
                    },
                    Some("error") => WorkerMsg::Error { id, error: v["error"].as_str().unwrap_or("?").to_string() },
                    Some("fatal") => WorkerMsg::Fatal(v["error"].as_str().unwrap_or("?").to_string()),
                    _ => continue,
                };
                on_msg(m);
            }
            let log = err_log.lock().unwrap().clone();
            on_msg(WorkerMsg::Fatal(format!("el proceso de Demucs terminó.\n{}", tail(&log))));
        });
        Ok(Worker { child, stdin, ready: false })
    }

    pub fn send(&mut self, id: u64, input: &Path, out_dir: &Path, stems: &[&str], model: &str) -> Result<(), String> {
        let req = serde_json::json!({ "id": id, "input": input, "out_dir": out_dir, "stems": stems, "model": model });
        writeln!(self.stdin, "{req}").and_then(|_| self.stdin.flush()).map_err(|e| format!("Demucs no responde: {e}"))
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn stem_label(name: &str) -> &'static str {
    match name {
        "vocals" => "voces",
        "no_vocals" => "instrumental",
        "no_drums" => "sin batería",
        "drums" => "batería",
        "bass" => "bajo",
        _ => "melodía y otros",
    }
}
