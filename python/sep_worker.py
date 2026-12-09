"""Sampler: proceso persistente de separación con Demucs.
Lee peticiones JSON por stdin (una por línea) y responde JSON por stdout.
Mantiene el modelo cargado para no pagar el arranque en cada separación."""
import json, os, subprocess, sys, time, types

def out(**kw):
    sys.stdout.write(json.dumps(kw) + "\n")
    sys.stdout.flush()

HOLD = r'''
import time
from gi.repository import Gio, GLib
bus = Gio.bus_get_sync(Gio.BusType.SYSTEM)
bus.call_sync("org.freedesktop.UPower.PowerProfiles", "/org/freedesktop/UPower/PowerProfiles",
    "org.freedesktop.UPower.PowerProfiles", "HoldProfile",
    GLib.Variant("(sss)", ("performance", "Separando audio", "sampler")), None, 0, -1, None)
while True: time.sleep(3600)
'''

def hold_performance():
    """Pide el perfil 'rendimiento' mientras dura el trabajo (se libera al terminar)."""
    for py in ("/usr/bin/python3", "/usr/bin/python"):
        if os.path.exists(py):
            try:
                return subprocess.Popen([py, "-I", "-c", HOLD], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            except Exception:
                pass
    return None

try:
    import numpy as np
    import soundfile as sf
    import torch
    torch.set_num_threads(os.cpu_count() or 4)
    import demucs.apply as dapply
    from demucs.pretrained import get_model
except Exception as e:
    out(type="fatal", error=f"No se pudo cargar Demucs: {e}")
    sys.exit(1)

current = {"id": 0}

class _Progress:
    def __init__(self, it, **kw):
        self.it = list(it)
    def __iter__(self):
        n = max(1, len(self.it))
        for i, x in enumerate(self.it):
            yield x
            out(type="progress", id=current["id"], value=(i + 1) / n)

dapply.tqdm = types.SimpleNamespace(tqdm=_Progress)

models = {}
def load(name):
    if name not in models:
        m = get_model(name)
        m.eval()
        models[name] = m
    return models[name]

load("htdemucs")
out(type="ready")

for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    req = json.loads(line)
    current["id"] = req["id"]
    hold = hold_performance()
    t0 = time.time()
    try:
        model = load(req.get("model", "htdemucs"))
        data, sr = sf.read(req["input"], dtype="float32", always_2d=True)
        wav = torch.from_numpy(data.T.copy())
        del data
        if wav.shape[0] == 1:
            wav = wav.repeat(2, 1)
        ref = wav.mean(0)
        m, s = ref.mean(), ref.std() + 1e-8
        x = (wav - m) / s
        del wav
        with torch.inference_mode():
            src = dapply.apply_model(model, x[None], shifts=0, split=True, overlap=0.1, progress=True, num_workers=0)[0]
        del x
        src = src * s + m
        names = list(model.sources)
        os.makedirs(req["out_dir"], exist_ok=True)
        stems = []
        for want in req.get("stems", ["vocals", "no_vocals"]):
            if want == "no_vocals":
                t = src.sum(0) - src[names.index("vocals")]
            elif want == "no_drums":
                t = src.sum(0) - src[names.index("drums")]
            else:
                t = src[names.index(want)]
            path = os.path.join(req["out_dir"], want + ".wav")
            sf.write(path, np.clip(t.numpy().T, -1, 1), sr, subtype="PCM_16")
            stems.append([want, path])
        del src
        out(type="done", id=req["id"], stems=stems, secs=time.time() - t0)
    except Exception as e:
        out(type="error", id=req["id"], error=str(e))
    finally:
        if hold:
            hold.terminate()
