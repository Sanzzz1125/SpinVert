<div align="center">

<img src="src-tauri/icons/128x128@2x.png" width="112" alt="Spinvert icon" />

# Spinvert

**Drop a file on the circle. Aim. Let go. Converted.**

An offline file converter that lives on your desktop as a single glass circle.<br/>
Photos, PDFs, Office files, data, video, audio, speech and AI tools, in one gesture.

[![License: MIT](https://img.shields.io/badge/license-MIT-3a78ff.svg)](LICENSE)
![macOS](https://img.shields.io/badge/macOS-11%2B-111?logo=apple)
![Windows](https://img.shields.io/badge/Windows-10%2B-0078d4?logo=windows)
![Linux](https://img.shields.io/badge/Linux-AppImage%20%C2%B7%20deb%20%C2%B7%20rpm-f6a700?logo=linux&logoColor=white)
![Size](https://img.shields.io/badge/installer-38%20MB-16b877)
![Offline](https://img.shields.io/badge/100%25-offline-8b5cf6)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/rings-dark.png" />
  <img src="docs/rings-light.png" alt="The Spinvert ring: lobby, photo formats, video tools and the compress ring with live size estimates" />
</picture>

<!-- Demo GIF goes here: docs/demo.gif -->

</div>

---

## ✨ Why Spinvert

- **One gesture, no windows.** Drag files onto the circle, a ring of formats opens around it, release on the one you want. No app to open, no menus, no dialogs.
- **Truly offline.** Your files never leave your computer. No accounts, no uploads, no telemetry.
- **Small and fast.** A 38 MB installer, a native Rust engine, and conversions running in parallel on every CPU core. Video re-wraps finish in about a second.
- **Smart, not just broad.** PDFs come back as *real* Word tables, scans are read with OCR, compression shows the size before you drop, and it never hands you a bigger file.
- **Never touches your originals.** Results land next to the source as `name_converted.ext`, and Undo moves them to the Trash.

## 🎯 What it converts

| Drop | Get |
|---|---|
| 🖼️ **Photos** | JPG · PNG · WEBP · HEIC · AVIF · TIFF · GIF · BMP · ICO · TGA · QOI · PDF. Camera RAW in. Rotation and colour profiles handled. |
| 📄 **PDFs** | **Editable Word** (real tables, colours, fonts) · Excel · CSV · Markdown · HTML · TXT · one image per page. **Scanned PDFs are read with OCR.** |
| 📝 **Office** | Word · Excel · PowerPoint · ODT · RTF · EPUB ↔ PDF (via LibreOffice, if installed). Word ↔ Markdown/HTML natively. |
| 📊 **Data** | CSV · TSV · JSON · YAML · XML · SQL · Markdown tables · Excel, in **any direction**. Every sheet, nested JSON flattened, `;`-CSV and old encodings detected. |
| 🎬 **Video** | MP4 · MOV · WEBM · MKV · AVI · GIF clip · Mute · Extract audio · 1080p / 720p. Lossless instant re-wrap when possible, HDR tone-mapped. |
| 🎵 **Audio** | MP3 · WAV · M4A · FLAC · OGG · OPUS · AIFF. Album art and tags kept. |
| 🗣️ **Speech** | Subtitles (**SRT**, **VTT**) and transcripts (**TXT**, **MD**) with timestamps. Offline Whisper, 99 languages, auto-detected. |
| 🤖 **AI tools** | **Upscale** 2× / 4× · **Remove background** (clear, white, or cropped) · rotate · flip · grayscale · square · clean EXIF. |

### 🗜️ The compress ring
Hold **⌥ Option / Alt** while dragging and the ring turns into compression levels: **Light · Balanced · Strong · Extreme · 50% · 1080p · 720p · Lossless**.
Every slice shows the **estimated result size before you drop** (`4.2 MB → 610 KB · −85%`). It works on photos, PDFs, video, audio, and even the pictures inside Word, PowerPoint and Excel files.

## 🚀 Install

Download the latest installer from **[Releases](https://github.com/Sanzzz1125/spinvert/releases/latest)**:

| Platform | File |
|---|---|
| macOS (Apple silicon / Intel) | `Spinvert_x.y.z_aarch64.dmg` / `_x64.dmg` |
| Windows | `Spinvert_x.y.z_x64-setup.exe` |
| Linux | `.AppImage` · `.deb` · `.rpm` |

> **macOS, first launch.** Spinvert is open source and not notarised by Apple, so macOS blocks it the first time.
> Open **System Settings → Privacy & Security** and click **Open Anyway**, or run once:
> ```sh
> xattr -cr /Applications/Spinvert.app
> ```

**Optional:** install [LibreOffice](https://www.libreoffice.org/download/) (free) for Word / Excel / PowerPoint → PDF.

## 🕹️ How to use

| Action | How |
|---|---|
| Convert | Drag files onto the circle → move toward a slice → release |
| Go deeper | Slices with `•••` or `✦` open a sub-ring. **Back** sits exactly where you came in |
| Compress | Hold **⌥ / Alt** while dragging |
| Paste | Copy files or an image → click the circle → **⌘V / Ctrl+V** → click a slice |
| Show / hide | **⌘⇧K / Ctrl+Shift+K**, from anywhere |
| Move the circle | Drag it |
| Favourites | **⌘, / Ctrl+,** opens the **Ring Workshop**: build a ring of your favourite formats that opens the moment you drop |
| Undo, recent files, settings | The Spinvert icon in the menu bar / system tray |

The first time you use **upscale**, **transcription** or (on Windows/Linux) **background removal**, Spinvert asks before downloading the AI model it needs (5 to 190 MB). After that it works offline.

## 🔒 Privacy

- Files are converted **on your computer** and never uploaded anywhere.
- **No accounts, analytics or telemetry.** Ever.
- Spinvert only reads files **you drop or paste** onto it; the engine refuses anything else.
- The network is used in exactly two cases: the **update check** (GitHub Releases, signed updates), and an **AI model download you confirm**, verified by SHA-256.

## 🧠 How it works

```mermaid
flowchart LR
    A[Drop files] --> B[Glass circle<br/>React + SVG ring]
    B -- aim + release --> C[Rust command<br/>convert_batch]
    C --> D{Worker pool<br/>one per core}
    D --> E[Photos<br/>image · webp · oxipng · moxcms]
    D --> F[PDF<br/>PDFium · lopdf · layout engine]
    D --> G[Office & data<br/>LibreOffice · calamine · serde]
    D --> H[Video & audio<br/>bundled FFmpeg]
    D --> I[Speech & AI<br/>whisper.cpp · tract ONNX · Apple Vision]
    E & F & G & H & I --> J[name_converted.ext<br/>next to the original]
```

- **Tauri 2** shell (Rust) with a **React 19 + TypeScript** ring rendered in SVG at display refresh rate. The hover state only toggles a class, so it never re-renders on mouse moves.
- **Every conversion runs in Rust** on a worker pool. One bad file can't crash a batch (each runs in its own `catch_unwind`), and progress streams to the UI at most 30 times a second.
- **Native touches on macOS:** real Liquid Glass behind the circle, a non-activating floating panel that sits over full-screen apps without stealing focus, and click-through around the circle.
- **PDF → Word** rebuilds the document from the PDF's own geometry: words, lines, paragraphs, and ruled tables reconstructed from their border lines, with merged cells, colours and fonts. Scans go through Apple Vision OCR, with table lines found in the pixels.

## 🛠️ Build from source

Requires **Node 20+**, **Rust 1.85+**, **CMake**, and on macOS the Xcode Command Line Tools.

```sh
git clone https://github.com/Sanzzz1125/spinvert.git
cd spinvert
npm install
npm run tauri dev      # run it
npm run release        # installers in src-tauri/target/release/bundle
```

PDFium and FFmpeg are downloaded and SHA-256-verified automatically on the first build.
`npm run release` is `tauri build` with your home folder stripped from the binary, so installers you share don't carry your username or folder layout.

### Tests

```sh
npm run check && npm test     # TypeScript + ring geometry tests
cd src-tauri && cargo test    # every converter, plus an end-to-end quality suite
```

The Rust suite builds real documents, runs them through every main path (PDF ↔ Word / Excel / Markdown, OCR on a scan, Word round trips, multi-sheet Excel, European CSVs, photo quality, compression) and checks that the **content** survives, not just that a file appears.

### Project layout

```
src/                   React UI
  app/                 the circle, drag handling, progress
  rings/rings.ts       ring data + geometry + hit-testing, in one file
  toast/  workshop/    result toast, Ring Workshop window
src-tauri/src/
  convert/             every converter (image, pdf, pdf_word, office, data, media, compress, ai, transcribe…)
  platform/            glass, panel, tray, shortcut, Vision OCR, clipboard
  state/               grants, settings, history, model downloads
scripts/               fetch PDFium / FFmpeg, generate icons
```

## 🗺️ Roadmap

- [ ] Meeting mode: record mic + system audio, transcript with **Me / Others** speaker labels
- [ ] Folder drops and batch rename
- [ ] High-quality upscale via Core ML
- [ ] OCR on Windows and Linux
- [ ] Local summaries of transcripts and documents

## 🙏 Credits

Built on the shoulders of [Tauri](https://tauri.app), [PDFium](https://pdfium.googlesource.com/pdfium/), [FFmpeg](https://ffmpeg.org), [whisper.cpp](https://github.com/ggerganov/whisper.cpp), [tract](https://github.com/sonos/tract), [Real-ESRGAN](https://github.com/xinntao/Real-ESRGAN), [ISNet](https://github.com/xuebinqin/DIS) and the Rust crates listed in `Cargo.toml`. Third-party licences: [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).

## 📄 License

[MIT](LICENSE) © Sanketh Thatikonda
