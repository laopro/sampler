use serde::{Deserialize, Serialize};

/// Categoría visual de un audio/clip (define su color).
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug, Default)]
pub enum Kind {
    Voice,
    Instrumental,
    #[default]
    Meme,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Voice, Kind::Instrumental, Kind::Meme];
    pub fn label(self) -> &'static str {
        match self {
            Kind::Voice => "Voz",
            Kind::Instrumental => "Instrumental",
            Kind::Meme => "Meme / otro",
        }
    }
}

/// Ajustes de un clip (o preset de un sample guardado).
#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
#[serde(default)]
pub struct Fx {
    /// 0..2 (1 = 100 %)
    pub volume: f32,
    /// semitonos
    pub pitch: f32,
    /// 0..1
    pub reverb: f32,
    /// segundos
    pub fade_in: f32,
    pub fade_out: f32,
    /// velocidad sin cambiar el tono (0.5..2, 1 = normal)
    pub tempo: f32,
}

impl Default for Fx {
    fn default() -> Self {
        Self { volume: 1.0, pitch: 0.0, reverb: 0.0, fade_in: 0.0, fade_out: 0.0, tempo: 1.0 }
    }
}

impl Fx {
    /// Razón de remuestreo por el tono solo.
    pub fn pitch_ratio(&self) -> f64 {
        2f64.powf(self.pitch as f64 / 12.0)
    }
    pub fn tempo_f(&self) -> f64 {
        (self.tempo as f64).clamp(0.5, 2.0)
    }
    /// Fuente consumida por segundo de timeline (tono x velocidad): largo de los clips.
    pub fn ratio(&self) -> f64 {
        self.pitch_ratio() * self.tempo_f()
    }
    /// Clave de caché de la versión estirada (milésimas), None si no hay estiramiento.
    pub fn tempo_key(&self) -> Option<u32> {
        let k = (self.tempo_f() * 1000.0).round() as u32;
        (k != 1000).then_some(k)
    }
}

/// Audio original importado (copiado a la carpeta del proyecto).
#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
pub struct Asset {
    pub id: u64,
    pub name: String,
    /// Ruta relativa a la carpeta del proyecto.
    pub file: String,
    #[serde(default)]
    pub kind: Kind,
}

#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
pub struct Track {
    pub id: u64,
    pub name: String,
    #[serde(default)]
    pub muted: bool,
    #[serde(default = "random_color")]
    pub color: [u8; 3],
    /// volumen de la pista (1 = 100 %)
    #[serde(default = "one")]
    pub gain: f32,
    #[serde(default)]
    pub solo: bool,
}

fn one() -> f32 {
    1.0
}

/// Color vivo al azar (tono aleatorio, saturación y brillo fijos).
pub fn random_color() -> [u8; 3] {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEED: AtomicU64 = AtomicU64::new(0);
    let mut x = SEED.fetch_add(0x9E37_79B9_7F4A_7C15, Ordering::Relaxed)
        ^ std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1);
    x ^= x >> 33;
    x = x.wrapping_mul(0xff51_afd7_ed55_8ccd);
    x ^= x >> 33;
    let h = (x % 360) as f32 / 60.0;
    let (s, v) = (0.62, 0.92);
    let c = v * s;
    let xx = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, xx, 0.0),
        1 => (xx, c, 0.0),
        2 => (0.0, c, xx),
        3 => (0.0, xx, c),
        4 => (xx, 0.0, c),
        _ => (c, 0.0, xx),
    };
    let m = v - c;
    [((r + m) * 255.0) as u8, ((g + m) * 255.0) as u8, ((b + m) * 255.0) as u8]
}

#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
pub struct Clip {
    pub id: u64,
    pub asset: u64,
    pub name: String,
    pub track: u64,
    /// Posición en el timeline (s).
    pub start: f64,
    /// Inicio dentro del audio fuente (s).
    pub offset: f64,
    /// Duración en el timeline (s).
    pub length: f64,
    #[serde(default)]
    pub fx: Fx,
    #[serde(default)]
    pub muted: bool,
}

impl Clip {
    pub fn end(&self) -> f64 {
        self.start + self.length
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
#[serde(default)]
pub struct Project {
    pub version: u32,
    pub next_id: u64,
    pub assets: Vec<Asset>,
    pub tracks: Vec<Track>,
    pub clips: Vec<Clip>,
    /// Región de exportación (entrada, salida) en segundos.
    pub region: Option<(f64, f64)>,
}

impl Default for Project {
    fn default() -> Self {
        Self::new()
    }
}

impl Project {
    pub fn new() -> Self {
        let mut p = Project { version: 1, next_id: 1, assets: vec![], tracks: vec![], clips: vec![], region: None };
        for _ in 0..3 {
            p.add_track();
        }
        p
    }

    pub fn new_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn add_track(&mut self) -> u64 {
        let id = self.new_id();
        let name = format!("Pista {}", self.tracks.len() + 1);
        self.tracks.push(Track { id, name, muted: false, color: random_color(), gain: 1.0, solo: false });
        id
    }

    pub fn track_index(&self, id: u64) -> Option<usize> {
        self.tracks.iter().position(|t| t.id == id)
    }
    pub fn asset(&self, id: u64) -> Option<&Asset> {
        self.assets.iter().find(|a| a.id == id)
    }
    pub fn clip(&self, id: u64) -> Option<&Clip> {
        self.clips.iter().find(|c| c.id == id)
    }
    pub fn clip_mut(&mut self, id: u64) -> Option<&mut Clip> {
        self.clips.iter_mut().find(|c| c.id == id)
    }
    /// Corrige valores imposibles de un archivo dañado o editado a mano (largos negativos, NaN, región invertida…).
    pub fn sanitize(&mut self) {
        // títulos de proyectos de video viejos (sin audio detrás) no suenan: fuera
        self.clips.retain(|c| c.asset != 0);
        let fin = |v: f64, d: f64| if v.is_finite() { v } else { d };
        for c in &mut self.clips {
            c.start = fin(c.start, 0.0);
            c.offset = fin(c.offset, 0.0).max(0.0);
            c.length = fin(c.length, 1.0).max(0.0);
            let f = &mut c.fx;
            let ok = |v: f32, d: f32| if v.is_finite() { v } else { d };
            f.volume = ok(f.volume, 1.0).clamp(0.0, 2.0);
            f.pitch = ok(f.pitch, 0.0).clamp(-12.0, 12.0);
            f.reverb = ok(f.reverb, 0.0).clamp(0.0, 1.0);
            f.fade_in = ok(f.fade_in, 0.0).max(0.0);
            f.fade_out = ok(f.fade_out, 0.0).max(0.0);
            f.tempo = ok(f.tempo, 1.0).clamp(0.5, 2.0);
        }
        for t in &mut self.tracks {
            t.gain = if t.gain.is_finite() { t.gain.clamp(0.0, 2.0) } else { 1.0 };
        }
        self.region = self.region.filter(|(a, b)| a.is_finite() && b.is_finite() && *a >= 0.0 && b > a);
    }
    pub fn end_time(&self) -> f64 {
        self.clips.iter().map(|c| c.end()).fold(0.0, f64::max)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn colores_distintos() {
        let v: Vec<_> = (0..5).map(|_| super::random_color()).collect();
        println!("{v:?}");
        assert!(v.windows(2).any(|w| w[0] != w[1]));
    }
}
