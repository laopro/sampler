# Sampler

Editor de audio ligero para armar mezclas y memes: importa audios (o el sonido de un video), recórtalos, ponlos en pistas y exporta a WAV o MP3.

## Qué hace

- Timeline con varias pistas, arrastrar y soltar, recortar bordes, dividir (S), copiar y pegar, unir y deshacer o rehacer.
- Por clip: volumen, velocidad sin cambiar el tono, tono en semitonos, reverb, fade in y fade out.
- Por pista: volumen, silencio, solo y color.
- Región I/O para exportar solo un trozo.
- Separar voz y música con [Demucs](https://github.com/facebookresearch/demucs). La primera vez instala su propio entorno de Python.
- Importar desde enlace (YouTube, TikTok…) con `yt-dlp`.
- Autoguardado, recuperación tras un cierre inesperado y proyectos recientes.
- Modo eco para equipos con pocos recursos. Se activa solo con 4 núcleos o menos, o con 4 GB de RAM o menos.
- Control remoto por MCP (`sampler --mcp`), para manejarlo desde un asistente de IA.

## Requisitos

- Linux x86_64
- `ffmpeg` y `ffprobe`
- Opcional: `yt-dlp` para importar desde enlace, y `python3` para separar voz y música.

En Arch o CachyOS:

```sh
sudo pacman -S ffmpeg yt-dlp python
```

## Instalar

Descarga `Sampler-x86_64.AppImage` desde [Releases](../../releases), dale permiso de ejecución y ábrelo:

```sh
chmod +x Sampler-x86_64.AppImage
./Sampler-x86_64.AppImage
```

## Compilar

```sh
cargo build --profile dist      # binario en target/dist/sampler
cargo test --release            # pruebas (necesitan ffmpeg)
./build-appimage.sh             # genera Sampler-x86_64.AppImage (necesita appimagetool)
```
