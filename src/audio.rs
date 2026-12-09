use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::model::Fx;

pub const SR: u32 = 44100;
const SRF: f64 = SR as f64;
pub const PEAK_BLOCK: usize = 256;
const I2F: f32 = 1.0 / 32768.0;

#[inline]
fn to_i16(x: f32) -> i16 {
    (x.clamp(-1.0, 1.0) * 32767.0) as i16
}

/// Audio decodificado (estéreo, 44.1 kHz, 16 bits) guardado en una caché en disco
/// y mapeado en memoria: no ocupa RAM propia del programa; el sistema lo carga
/// y lo libera solo según se use. La siguiente vez que abres el proyecto carga al instante.
pub struct AudioData {
    /// None = sin datos (silencio)
    map: Option<memmap2::Mmap>,
    frames: usize,
    pub peaks: Vec<f32>,
}

impl AudioData {
    fn open(path: &Path) -> Result<Self, String> {
        let f = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let _ = f.set_modified(std::time::SystemTime::now());
        let map = unsafe { memmap2::Mmap::map(&f) }.map_err(|e| e.to_string())?;
        let frames = map.len() / 4;
        if frames == 0 {
            return Err("audio vacío".into());
        }
        let mut d = AudioData { map: Some(map), frames, peaks: Vec::new() };
        let s = d.samples();
        d.peaks = s
            .chunks(PEAK_BLOCK * 2)
            .map(|c| c.iter().fold(0u16, |m, x| m.max(x.unsigned_abs())) as f32 * I2F)
            .collect();
        // soltar las páginas ya leídas: el sistema las vuelve a cargar solo cuando suenan
        #[cfg(unix)]
        if let Some(m) = &d.map {
            unsafe {
                let _ = m.unchecked_advise(memmap2::UncheckedAdvice::DontNeed);
            }
        }
        Ok(d)
    }
    #[inline]
    fn samples(&self) -> &[i16] {
        // el mapa empieza alineado a página: es seguro verlo como i16
        match &self.map {
            Some(m) => unsafe { std::slice::from_raw_parts(m.as_ptr() as *const i16, self.frames * 2) },
            None => &[],
        }
    }
    pub fn len(&self) -> usize {
        self.frames
    }
    /// ¿No tiene datos de audio?
    pub fn is_silent(&self) -> bool {
        self.map.is_none()
    }
    pub fn duration(&self) -> f64 {
        self.frames as f64 / SRF
    }
    #[inline]
    pub fn at(&self, i: usize) -> (f32, f32) {
        let s = self.samples();
        if 2 * i + 1 >= s.len() {
            return (0.0, 0.0);
        }
        (s[2 * i] as f32 * I2F, s[2 * i + 1] as f32 * I2F)
    }
    /// Pico máximo entre t0 y t1 (segundos).
    pub fn peak(&self, t0: f64, t1: f64) -> f32 {
        if self.peaks.is_empty() {
            return 0.0;
        }
        let b0 = ((t0.max(0.0) * SRF) as usize / PEAK_BLOCK).min(self.peaks.len() - 1);
        let b1 = ((t1.max(0.0) * SRF) as usize / PEAK_BLOCK).clamp(b0, self.peaks.len() - 1);
        self.peaks[b0..=b1].iter().fold(0f32, |m, x| m.max(*x))
    }
}

/// Trabajos pesados en segundo plano (decodificar, cambiar velocidad, Demucs, exportar):
/// corren con prioridad baja para que la interfaz y el audio no se traben en equipos modestos.
pub trait Background {
    fn background(&mut self) -> &mut Self;
}

impl Background for std::process::Command {
    fn background(&mut self) -> &mut Self {
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::process::CommandExt;
            // SAFETY: setpriority es seguro entre fork y exec (no reserva memoria ni toma locks)
            unsafe {
                self.pre_exec(|| {
                    libc::setpriority(libc::PRIO_PROCESS, 0, 10);
                    Ok(())
                });
            }
        }
        self
    }
}

fn cache_dir() -> std::path::PathBuf {
    crate::app::cache_root().join("pcm")
}

/// Borra de la caché lo que no se usa hace más de 30 días.
pub fn clean_cache() {
    let Ok(rd) = std::fs::read_dir(cache_dir()) else { return };
    let limit = std::time::Duration::from_secs(30 * 24 * 3600);
    for e in rd.flatten() {
        let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|el| el > limit);
        if old {
            let _ = std::fs::remove_file(e.path());
        }
    }
}


pub(crate) fn cache_path(src: &Path) -> Result<std::path::PathBuf, String> {
    use std::hash::{Hash, Hasher};
    let meta = std::fs::metadata(src).map_err(|e| e.to_string())?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    std::fs::canonicalize(src).unwrap_or_else(|_| src.to_path_buf()).hash(&mut h);
    meta.len().hash(&mut h);
    meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos()).hash(&mut h);
    let dir = cache_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join(format!("{:016x}.pcm", h.finish())))
}

/// Cadena de filtros atempo para una velocidad cualquiera (cada uno admite 0.5..2).
fn atempo_chain(mut t: f64) -> String {
    let mut parts = vec![];
    while t > 2.0 {
        parts.push("atempo=2.0".to_string());
        t /= 2.0;
    }
    while t < 0.5 {
        parts.push("atempo=0.5".to_string());
        t /= 0.5;
    }
    parts.push(format!("atempo={t:.5}"));
    parts.join(",")
}

/// Versión del audio `src` con velocidad `key`/1000 sin cambiar el tono (ffmpeg atempo),
/// guardada en la caché PCM junto a la original. Bloquea: llamar desde un hilo.
pub fn stretched(src: &Path, key: u32) -> Result<AudioData, String> {
    let pcm = cache_path(src)?;
    let dst = pcm.with_extension(format!("t{key}.pcm"));
    if let Ok(d) = AudioData::open(&dst) {
        return Ok(d);
    }
    if !pcm.exists() {
        decode_file(src)?;
    }
    let tmp = dst.with_extension(format!("tmp{}", std::process::id()));
    let t = key as f64 / 1000.0;
    // rubberband suena mejor con música; si falla, cadena de atempo
    let mut last = String::new();
    let mut ok = false;
    for filter in [format!("rubberband=tempo={t:.5}:pitchq=quality"), atempo_chain(t)] {
        let o = std::process::Command::new("ffmpeg")
            .background()
            .args(["-y", "-v", "error", "-nostdin", "-f", "s16le", "-ar", "44100", "-ac", "2", "-i"])
            .arg(&pcm)
            .args(["-af", &filter, "-f", "s16le", "-ar", "44100", "-ac", "2"])
            .arg(&tmp)
            .output()
            .map_err(|e| format!("ffmpeg no disponible: {e}"))?;
        if o.status.success() {
            ok = true;
            break;
        }
        last = String::from_utf8_lossy(&o.stderr).trim().to_string();
    }
    if !ok {
        let _ = std::fs::remove_file(&tmp);
        return Err(last);
    }
    std::fs::rename(&tmp, &dst).map_err(|e| e.to_string())?;
    AudioData::open(&dst)
}

/// Escribe PCM directo a disco mientras se decodifica (casi sin RAM).
struct PcmWriter {
    w: std::io::BufWriter<std::fs::File>,
    tmp: std::path::PathBuf,
    dst: std::path::PathBuf,
    frames: usize,
    // remuestreo en streaming a 44.1 kHz
    ratio: f64,
    next: f64,
    n: u64,
    prev: (f32, f32),
}

impl PcmWriter {
    fn new(dst: &Path) -> Result<Self, String> {
        let tmp = dst.with_extension(format!("tmp{}", std::process::id()));
        let f = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
        Ok(Self { w: std::io::BufWriter::with_capacity(1 << 16, f), tmp, dst: dst.to_path_buf(), frames: 0, ratio: 1.0, next: 0.0, n: 0, prev: (0.0, 0.0) })
    }
    fn set_rate(&mut self, rate: u32) {
        self.ratio = rate as f64 / SRF;
    }
    #[inline]
    fn emit(&mut self, l: f32, r: f32) {
        use std::io::Write;
        let mut b = [0u8; 4];
        b[..2].copy_from_slice(&to_i16(l).to_le_bytes());
        b[2..].copy_from_slice(&to_i16(r).to_le_bytes());
        let _ = self.w.write_all(&b);
        self.frames += 1;
    }
    #[inline]
    fn push(&mut self, l: f32, r: f32) {
        if self.ratio == 1.0 {
            return self.emit(l, r);
        }
        let n = self.n as f64;
        while self.next <= n {
            let fr = (self.next - (n - 1.0)) as f32;
            let (pl, pr) = if self.n == 0 { (l, r) } else { self.prev };
            self.emit(pl + (l - pl) * fr, pr + (r - pr) * fr);
            self.next += self.ratio;
        }
        self.prev = (l, r);
        self.n += 1;
    }
    fn finish(mut self) -> Result<AudioData, String> {
        use std::io::Write;
        self.w.flush().map_err(|e| e.to_string())?;
        drop(self.w);
        if self.frames == 0 {
            let _ = std::fs::remove_file(&self.tmp);
            return Err("audio vacío".into());
        }
        std::fs::rename(&self.tmp, &self.dst).map_err(|e| e.to_string())?;
        AudioData::open(&self.dst)
    }
    fn discard(self) {
        let _ = std::fs::remove_file(&self.tmp);
    }
}

pub fn decode_file(path: &Path) -> Result<AudioData, String> {
    let cache = cache_path(path)?;
    if let Ok(d) = AudioData::open(&cache) {
        return Ok(d);
    }
    let mut w = PcmWriter::new(&cache)?;
    let first = decode_symphonia(path, &mut w);
    let res = if first.is_ok() && w.frames > 0 {
        w.finish()
    } else {
        w.discard();
        let mut w = PcmWriter::new(&cache)?;
        match decode_ffmpeg(path, &mut w) {
            Ok(()) => w.finish(),
            Err(e2) => {
                w.discard();
                Err(format!("{} / ffmpeg: {e2}", first.err().unwrap_or_else(|| "audio vacío".into())))
            }
        }
    };
    release_memory();
    res
}

/// Devuelve al sistema la memoria libre que glibc se queda guardada.
pub fn release_memory() {
    #[cfg(target_os = "linux")]
    unsafe {
        libc::malloc_trim(0);
    }
}

fn decode_symphonia(path: &Path, w: &mut PcmWriter) -> Result<(), String> {
    use symphonia::core::audio::SampleBuffer;
    use symphonia::core::codecs::{CODEC_TYPE_NULL, DecoderOptions};
    use symphonia::core::errors::Error as SErr;
    use symphonia::core::formats::FormatOptions;
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;
    use symphonia::core::probe::Hint;

    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let probed = symphonia::default::get_probe()
        .format(&hint, mss, &FormatOptions::default(), &MetadataOptions::default())
        .map_err(|e| e.to_string())?;
    let mut format = probed.format;
    let track = format.tracks().iter().find(|t| t.codec_params.codec != CODEC_TYPE_NULL).ok_or("sin pista de audio")?;
    let track_id = track.id;
    w.set_rate(track.codec_params.sample_rate.unwrap_or(SR));
    let mut decoder = symphonia::default::get_codecs().make(&track.codec_params, &DecoderOptions::default()).map_err(|e| e.to_string())?;
    let mut sb: Option<SampleBuffer<f32>> = None;
    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SErr::IoError(_)) | Err(SErr::ResetRequired) => break,
            Err(e) => return Err(e.to_string()),
        };
        if packet.track_id() != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(buf) => {
                let spec = *buf.spec();
                w.set_rate(spec.rate);
                let ch = spec.channels.count().max(1);
                if sb.as_ref().is_none_or(|b| b.capacity() < buf.capacity() * ch) {
                    sb = Some(SampleBuffer::<f32>::new(buf.capacity() as u64, spec));
                }
                let b = sb.as_mut().unwrap();
                b.copy_interleaved_ref(buf);
                for f in b.samples().chunks(ch) {
                    w.push(f[0], if ch > 1 { f[1] } else { f[0] });
                }
            }
            Err(SErr::DecodeError(_)) => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(())
}

fn decode_ffmpeg(path: &Path, w: &mut PcmWriter) -> Result<(), String> {
    use std::io::Read;
    let mut child = std::process::Command::new("ffmpeg")
        .background()
        .args(["-v", "error", "-nostdin", "-i"])
        .arg(path)
        .args(["-f", "s16le", "-ac", "2", "-ar", "44100", "-"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("no se pudo ejecutar ffmpeg: {e}"))?;
    let mut out = child.stdout.take().ok_or("sin salida")?;
    let mut buf = vec![0u8; 1 << 16];
    let mut rest: Vec<u8> = Vec::new();
    loop {
        let n = out.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        rest.extend_from_slice(&buf[..n]);
        let whole = rest.len() / 4 * 4;
        for f in rest[..whole].chunks_exact(4) {
            w.emit(i16::from_le_bytes([f[0], f[1]]) as f32 * I2F, i16::from_le_bytes([f[2], f[3]]) as f32 * I2F);
        }
        rest.drain(..whole);
    }
    let o = child.wait_with_output().map_err(|e| e.to_string())?;
    if !o.status.success() || w.frames == 0 {
        return Err(String::from_utf8_lossy(&o.stderr).trim().to_string());
    }
    Ok(())
}

#[inline]
fn env(i: usize, n: usize, fi: usize, fo: usize) -> f32 {
    let mut g = 1.0;
    if i < fi {
        g *= i as f32 / fi as f32;
    }
    if i + fo > n {
        g *= (n - i) as f32 / fo as f32;
    }
    g
}

struct Comb {
    buf: Vec<f32>,
    i: usize,
    store: f32,
}
impl Comb {
    #[inline]
    fn tick(&mut self, x: f32) -> f32 {
        let y = self.buf[self.i];
        self.store = y * 0.8 + self.store * 0.2;
        self.buf[self.i] = x + self.store * 0.84;
        self.i += 1;
        if self.i == self.buf.len() {
            self.i = 0;
        }
        y
    }
}
struct Allpass {
    buf: Vec<f32>,
    i: usize,
}
impl Allpass {
    #[inline]
    fn tick(&mut self, x: f32) -> f32 {
        let b = self.buf[self.i];
        self.buf[self.i] = x + b * 0.5;
        self.i += 1;
        if self.i == self.buf.len() {
            self.i = 0;
        }
        b - x
    }
}

/// Reverb de un canal, en tiempo real (unos KB de estado, nada de audio copiado).
struct RevChan {
    combs: [Comb; 6],
    aps: [Allpass; 3],
}
impl RevChan {
    fn new(spread: usize) -> Self {
        Self {
            combs: [1116, 1188, 1277, 1356, 1422, 1491].map(|n| Comb { buf: vec![0.0; n + spread], i: 0, store: 0.0 }),
            aps: [556, 441, 341].map(|n| Allpass { buf: vec![0.0; n + spread], i: 0 }),
        }
    }
    #[inline]
    fn tick(&mut self, x: f32) -> f32 {
        let inp = x * 0.02;
        let mut y = 0.0;
        for c in self.combs.iter_mut() {
            y += c.tick(inp);
        }
        for a in self.aps.iter_mut() {
            y = a.tick(y);
        }
        y
    }
}
pub struct Reverb {
    l: RevChan,
    r: RevChan,
}
impl Reverb {
    fn new() -> Self {
        Self { l: RevChan::new(0), r: RevChan::new(23) }
    }
    #[inline]
    fn tick(&mut self, (l, r): (f32, f32), amount: f32) -> (f32, f32) {
        let (dry, wet) = (1.0 - amount * 0.35, amount * 3.0);
        (l * dry + self.l.tick(l) * wet, r * dry + self.r.tick(r) * wet)
    }
}

const REVERB_TAIL: usize = (SR as f64 * 1.8) as usize;

/// Un clip que suena: se lee directo del audio fuente y volumen, fundidos,
/// pitch y reverb se calculan al vuelo (no se guarda ninguna copia procesada).
#[derive(Clone)]
pub struct Item {
    at: usize,
    data: Arc<AudioData>,
    off: f64,
    len: usize,
    ratio: f64,
    gain: f32,
    fi: usize,
    fo: usize,
    reverb: f32,
    /// identidad estable (id del clip) para conservar la cola de reverb en cambios en vivo; 0 = ninguna
    pub key: u64,
}

impl Item {
    /// `at`: frame de inicio en la mezcla; `off_s`: inicio en la fuente; `len_s`: duración que suena.
    pub fn new(at: usize, data: Arc<AudioData>, off_s: f64, len_s: f64, fx: &Fx) -> Item {
        let ratio = fx.ratio();
        let off = (off_s.max(0.0) * SRF).min(data.len() as f64);
        let max_out = ((data.len() as f64 - 1.0 - off) / ratio).max(0.0) as usize;
        let len = ((len_s.max(0.0) * SRF) as usize).min(max_out);
        let fi = ((fx.fade_in as f64 * SRF) as usize).max(64).min(len);
        let fo = ((fx.fade_out as f64 * SRF) as usize).max(64).min(len);
        Item { at, data, off, len, ratio, gain: fx.volume, fi, fo, reverb: if fx.reverb > 0.001 { fx.reverb } else { 0.0 }, key: 0 }
    }
    pub fn end(&self) -> usize {
        self.at + self.len + if self.reverb > 0.0 { REVERB_TAIL } else { 0 }
    }
    /// Muestra sin reverb en el frame `i` del clip.
    #[inline]
    fn dry(&self, i: usize) -> (f32, f32) {
        if i >= self.len {
            return (0.0, 0.0);
        }
        let g = self.gain * env(i, self.len, self.fi, self.fo);
        if self.ratio == 1.0 {
            let (l, r) = self.data.at(self.off as usize + i);
            return (l * g, r * g);
        }
        let p = self.off + i as f64 * self.ratio;
        let k = p as usize;
        if k + 1 >= self.data.len() {
            return (0.0, 0.0);
        }
        let fr = (p - k as f64) as f32;
        let (l0, r0) = self.data.at(k);
        let (l1, r1) = self.data.at(k + 1);
        ((l0 + (l1 - l0) * fr) * g, (r0 + (r1 - r0) * fr) * g)
    }
}

/// Mezclador: suma los clips activos frame a frame.
struct Mixer {
    items: Vec<(Item, Option<Box<Reverb>>)>,
}
impl Mixer {
    fn new(mut items: Vec<Item>) -> Self {
        items.sort_by_key(|i| i.at);
        Self { items: items.into_iter().map(|i| (i, None)).collect() }
    }
    fn end(&self) -> usize {
        self.items.iter().map(|(i, _)| i.end()).max().unwrap_or(0)
    }
    #[inline]
    fn frame(&mut self, f: usize) -> (f32, f32) {
        let (mut l, mut r) = (0.0f32, 0.0f32);
        for (it, rev) in self.items.iter_mut() {
            if it.at > f {
                break;
            }
            if f >= it.end() {
                continue;
            }
            let mut s = it.dry(f - it.at);
            if it.reverb > 0.0 {
                s = rev.get_or_insert_with(|| Box::new(Reverb::new())).tick(s, it.reverb);
            }
            l += s.0;
            r += s.1;
        }
        (l, r)
    }
}

/// Mezcla los items directo a un WAV (sin armar la mezcla en RAM). Devuelve los frames escritos.
pub fn write_wav_items(path: &Path, items: Vec<Item>, min_frames: usize) -> Result<usize, String> {
    write_wav_range(path, items, min_frames, None)
}

/// Igual, pero `max_frames` recorta el largo exacto (exportar una región).
pub fn write_wav_range(path: &Path, items: Vec<Item>, min_frames: usize, max_frames: Option<usize>) -> Result<usize, String> {
    let mut m = Mixer::new(items);
    let n = max_frames.unwrap_or_else(|| m.end().max(min_frames));
    let spec = hound::WavSpec { channels: 2, sample_rate: SR, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut w = hound::WavWriter::create(path, spec).map_err(|e| e.to_string())?;
    for f in 0..n {
        let (l, r) = m.frame(f);
        w.write_sample(to_i16(l)).map_err(|e| e.to_string())?;
        w.write_sample(to_i16(r)).map_err(|e| e.to_string())?;
    }
    w.finalize().map_err(|e| e.to_string())?;
    Ok(n)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PlayMode {
    Timeline,
    Preview,
}

type Pending = Arc<Mutex<Option<Vec<Item>>>>;

pub struct Player {
    /// La salida de audio solo se abre al reproducir y se cierra tras un rato en silencio:
    /// abierta, el sistema de audio despierta la app ~40 veces por segundo aunque no suene nada.
    stream: Option<rodio::OutputStream>,
    sink: Option<rodio::Sink>,
    started: Instant,
    pub start_pos: f64,
    length: f64,
    pub mode: Option<PlayMode>,
    pub error: Option<String>,
    pending: Option<Pending>,
    /// desde cuándo no suena nada (con la salida abierta)
    idle_since: Option<Instant>,
}

/// Segundos sin sonar tras los que se suelta la salida de audio.
pub const AUDIO_IDLE_CLOSE: u64 = 10;

impl Player {
    pub fn new() -> Self {
        Self { stream: None, sink: None, started: Instant::now(), start_pos: 0.0, length: 0.0, mode: None, error: None, pending: None, idle_since: None }
    }

    /// Abre la salida de audio si no está abierta.
    fn open(&mut self) -> bool {
        if self.stream.is_some() {
            return true;
        }
        // búfer pequeño = reproducir/pausar sin retraso
        let low = rodio::OutputStreamBuilder::from_default_device()
            .and_then(|b| b.with_buffer_size(rodio::cpal::BufferSize::Fixed(1024)).open_stream());
        match low.or_else(|_| rodio::OutputStreamBuilder::open_default_stream()) {
            Ok(mut s) => {
                s.log_on_drop(false);
                self.stream = Some(s);
                true
            }
            Err(e) => {
                self.error = Some(format!("No se pudo abrir la salida de audio: {e}"));
                false
            }
        }
    }

    /// Cierra la salida si lleva un rato sin sonar. Devuelve cuánto falta para revisarlo otra vez.
    pub fn idle_tick(&mut self) -> Option<std::time::Duration> {
        if self.mode.is_some() || self.stream.is_none() {
            self.idle_since = None;
            return None;
        }
        let t = *self.idle_since.get_or_insert_with(Instant::now);
        let limit = std::time::Duration::from_secs(AUDIO_IDLE_CLOSE);
        if t.elapsed() >= limit {
            self.sink = None;
            self.stream = None;
            self.idle_since = None;
            return None;
        }
        Some(limit - t.elapsed() + std::time::Duration::from_millis(50))
    }


    /// Mezcla en tiempo real desde `from` (frames). `endless`: sigue en silencio hasta pausar.
    fn play_items(&mut self, items: Vec<Item>, from: usize, start_pos: f64, mode: PlayMode, endless: bool) {
        self.stop();
        if !self.open() {
            return;
        }
        let Some(stream) = &self.stream else { return };
        let mixer = Mixer::new(items.into_iter().filter(|i| i.end() > from).collect());
        let end = if endless { usize::MAX } else { mixer.end().max(from) };
        let sink = rodio::Sink::connect_new(stream.mixer());
        let pending = Arc::new(Mutex::new(None));
        self.pending = endless.then(|| pending.clone());
        sink.append(MixSource { mixer, frame: from, end, right: None, pending, tick: 0 });
        self.sink = Some(sink);
        self.started = Instant::now();
        self.start_pos = start_pos;
        self.length = if endless { f64::INFINITY } else { (end - from) as f64 / SRF };
        self.mode = Some(mode);
    }

    pub fn play_mix(&mut self, items: Vec<Item>, start_pos: f64, mode: PlayMode) {
        self.play_items(items, (start_pos * SRF) as usize, start_pos, mode, true);
    }

    /// Escuchar un tramo de un audio (sin copiarlo).
    pub fn play_preview(&mut self, data: Arc<AudioData>, from: f64, to: f64) {
        let item = Item::new(0, data, from, to - from, &Fx::default());
        self.play_items(vec![item], 0, from, PlayMode::Preview, false);
    }

    /// Reemplaza lo que suena sin cortar (mutear, mover, volumen…).
    pub fn update_items(&mut self, items: Vec<Item>) {
        let Some(p) = &self.pending else { return };
        if let Ok(mut g) = p.lock() {
            *g = Some(items);
        }
    }

    pub fn stop(&mut self) {
        self.pending = None;
        if let Some(s) = self.sink.take() {
            s.stop();
        }
        self.mode = None;
    }

    /// Posición actual si sigue sonando; si terminó, detiene.
    pub fn position(&mut self) -> Option<f64> {
        self.mode?;
        let el = self.started.elapsed().as_secs_f64();
        if el >= self.length || self.sink.as_ref().is_none_or(|s| s.empty()) {
            self.stop();
            return None;
        }
        Some(self.start_pos + el)
    }

    pub fn peek(&self) -> Option<f64> {
        self.mode.map(|_| self.start_pos + self.started.elapsed().as_secs_f64().min(self.length))
    }

    pub fn is(&self, m: PlayMode) -> bool {
        self.mode == Some(m)
    }
}

struct MixSource {
    mixer: Mixer,
    frame: usize,
    end: usize,
    right: Option<f32>,
    pending: Pending,
    tick: u32,
}

impl Iterator for MixSource {
    type Item = f32;
    #[inline]
    fn next(&mut self) -> Option<f32> {
        if let Some(r) = self.right.take() {
            return Some(r);
        }
        if self.frame >= self.end {
            return None;
        }
        self.tick += 1;
        if self.tick >= 512 {
            self.tick = 0;
            if let Ok(mut g) = self.pending.try_lock() {
                if let Some(items) = g.take() {
                    let mut nm = Mixer::new(items);
                    // conserva la cola de reverb de los clips que siguen sonando
                    for (it, rev) in nm.items.iter_mut() {
                        if it.key != 0 {
                            if let Some((_, old)) = self.mixer.items.iter_mut().find(|(o, _)| o.key == it.key) {
                                *rev = old.take();
                            }
                        }
                    }
                    self.mixer = nm;
                }
            }
        }
        let (l, r) = self.mixer.frame(self.frame);
        self.frame += 1;
        self.right = Some(r.clamp(-1.0, 1.0));
        Some(l.clamp(-1.0, 1.0))
    }
}

impl rodio::Source for MixSource {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> rodio::ChannelCount {
        2
    }
    fn sample_rate(&self) -> rodio::SampleRate {
        SR
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_roundtrip_mix_and_project_json() {
        let n = SR as usize;
        let dir = std::env::temp_dir().join(format!("sampler-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("t.wav");
        let spec = hound::WavSpec { channels: 2, sample_rate: SR, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        let mut w = hound::WavWriter::create(&p, spec).unwrap();
        for i in 0..n {
            let x = to_i16((i as f32 * 440.0 * std::f32::consts::TAU / SR as f32).sin() * 0.5);
            w.write_sample(x).unwrap();
            w.write_sample(x).unwrap();
        }
        w.finalize().unwrap();
        let d = Arc::new(decode_file(&p).unwrap());
        assert!((d.duration() - 1.0).abs() < 0.01);
        assert!(d.peak(0.2, 0.3) > 0.4);
        // mezcla directa = fuente con volumen
        let it = Item::new(10, d.clone(), 0.0, 0.5, &Fx { volume: 0.5, ..Default::default() });
        assert_eq!(it.end(), 10 + n / 2);
        assert!((it.dry(1000).0 - d.at(1000).0 * 0.5).abs() < 1e-4);
        // pitch +12: consume el doble de fuente; reverb: deja cola
        let fx = Fx { pitch: 12.0, reverb: 0.5, ..Default::default() };
        let it2 = Item::new(0, d.clone(), 0.0, 2.0, &fx);
        assert!(it2.len <= n / 2 && it2.end() > it2.len);
        let out = dir.join("mix.wav");
        let frames = write_wav_items(&out, vec![it, it2], 0).unwrap();
        assert!(frames > n / 2);
        assert!(decode_file(&out).unwrap().peak(0.1, 0.2) > 0.1);
        let mut proj = crate::model::Project::new();
        proj.clips.push(crate::model::Clip { id: 99, asset: 1, name: "x".into(), track: 1, start: 1.0, offset: 0.0, length: 0.5, fx: Fx::default(), muted: false });
        let js = serde_json::to_string(&proj).unwrap();
        assert_eq!(serde_json::from_str::<crate::model::Project>(&js).unwrap(), proj);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
