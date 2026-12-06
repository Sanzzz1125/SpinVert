# Spinvert

A desktop file converter that lives on the desktop as one glass circle. Drag
files onto it, a radial ring menu opens, aim at a format, release, and the
result is saved next to the original as `<name>_converted.<ext>`. 100% offline.
No accounts, no telemetry. Open source (MIT), macOS first, then Windows and Linux.

Full product spec: `Spinvert Blueprint.pdf` (repo root, not committed).
Prior art: flipfile (github.com/wcksnrdn/flipfile, MIT). Use it as a reference
only: write original code, never copy files or branding. Spinvert must be
smaller, smoother and more consistent across platforms than flipfile.

## Stack
- Tauri 2 (Rust, edition 2024) + React 19 + TypeScript 6 + Vite. Plain CSS, no
  UI library, no web fonts (system UI font only).
- Rust does every conversion. The frontend only renders the ring and calls
  commands.
- Tauri plugins: opener, updater, process, global-shortcut. Tray icon enabled.

## Rules
- Never modify or move the original file. Outputs get a unique name next to
  the original (name_converted.ext, name_converted 2.ext...).
- One bad file must never crash the batch: wrap each file's conversion in
  catch_unwind and set panic = "unwind" in release.
- Convert files in parallel on a thread pool sized to CPU cores (capped by a
  RAM budget for heavy jobs), and report progress through a tauri::ipc::Channel.
- Only paths the user actually dropped or pasted may be converted (keep a
  grants list in Rust).
- Strict CSP. No network calls except (a) the updater and (b) model downloads
  the user explicitly confirms in the UI. Downloads are SHA-256 verified.
- Keep modules small: src-tauri/src/{convert,platform,state},
  src/{app,rings,toast,shared}.
- The ring layout lives in ONE file (src/rings/rings.ts): ring data +
  geometry + hit-testing, so the UI and the hit-test can never drift apart.
- Write tests first for Rust converters. Every output format has a test.

## Smoothness rules (the app must never feel laggy)
- 60/120 fps ring: only animate `transform` and `opacity`; transitions <= 180ms.
- SVG slice paths are computed once per ring and memoised; hover only toggles
  a class. Never rebuild paths on pointer/drag events.
- Drag-over handlers do O(1) maths and call setState only when the hovered
  slice index actually changes.
- Never block the Rust main thread. Conversions run on worker threads;
  commands are async; progress events are throttled to <= 30/s.
- Heavy engines (PDFium, ONNX, Whisper) load lazily and stay warm after first use.
- Frontend bundle stays small (target < 200 KB JS gzipped total).

## Ring geometry
Window 320x320 transparent, decorations false, shadow false, always on top.
Stage 300px. Core 120px (scales to 0.86 while dragging). Dead zone = 60*0.86.
Ring inner = dead zone + 6, outer = 118. Segment gap 3px, corner radius 7px,
hovered slice pops out 5px. Slice angle = 2PI/n, first slice at -PI/2.
Hit test: drag position -> CSS point -> distance + angle from centre -> slice
index. Tauri's drag position is typed PhysicalPosition but wry passes raw
values: macOS (points) and Linux (GTK) are already CSS px; only Windows
(WebView2, ScreenToClient) is device px and must be divided by devicePixelRatio.
VITE_DEBUG_DROP=1 draws the computed point and logs distance/angle.
Smart start: if every dropped file is one kind, open that ring directly.
Ring gallery for visual review: http://localhost:1420/src/debug/gallery.html

## Platform notes
- macOS glass: CSS backdrop-filter cannot blur the desktop. A native
  NSGlassEffectView (macOS 26+) or NSVisualEffectView sits behind the webview
  (src-tauri/src/platform/glass.rs). Windows/Linux use a CSS frosted fallback.
- macOS window: the circle is a non-activating floating NSPanel
  (tauri-nspanel, src-tauri/src/platform/spaces.rs) so it shows over
  full-screen apps and never steals focus. Info.plist sets LSUIElement (no
  Dock icon). The window starts hidden and is shown at the end of setup.
- Click-through: outside the circle the window ignores the mouse so the
  desktop behind stays clickable (src-tauri/src/platform/passthrough.rs).
- Alt/Option ring: polled from Rust (macOS NSEvent, Windows GetAsyncKeyState).
  Linux (Wayland) cannot poll keys, so the lobby gets a Compress slice there.
- Video/audio: bundled ffmpeg + ffprobe sidecars (separate executables,
  licence text shipped alongside).
- AI models (upscale, remove BG, whisper, VAD) are NOT bundled. Downloaded on
  first use after a confirm prompt into app data. Remove BG uses Apple Vision
  on macOS and BiRefNet ONNX (MIT) elsewhere. Never RMBG-1.4 (non-commercial).
- Distribution: unsigned .dmg (users right-click -> Open once), Windows NSIS,
  Linux AppImage/deb/rpm. Updater signed with minisign.

## Build phases (commit after each)
0 Shell: glass circle, tray, shortcut, click-through        <- done
1 Ring menu + drag-drop hit-testing                         <- done
2 Rust pipeline + image formats + PDF                       <- done
3 Office and data via LibreOffice/calamine                  <- done
4 Video/audio via ffmpeg sidecar                           <- done (live ffmpeg test pending: cargo test -- --ignored)
5 Alt compress ring with live estimates                     <- done
6 Transcribe (Whisper)                                      <- done
7 AI upscale + remove BG (models on demand)                 <- done
8 Toast, history/Undo, settings, paste, Ring Workshop       <- done
9 CI, release builds, updater, Homebrew cask, README         <- done (GitHub: Sanzzz1125/spinvert)
Quality pass 1 <- done: PDF->Word/MD/HTML/TXT layout engine (pdf_word.rs),
  natural page order, 4:4:4 JPEG for graphics, album art kept, CSV
  separator/encoding sniffing, one file per spreadsheet sheet, new icons
  (scripts/make-icons.mjs; graphite ring icon).
Quality pass 2 <- done: native DOCX->MD/HTML/TXT (docx_read.rs), native
  MD->DOCX (md_word.rs; MD->PDF/ODT/RTF/EPUB go through it), PDF->XLSX/CSV,
  PDF compress for ICC images, MOV/MKV->MP4 stream copy + HDR tone-map,
  nested JSON flattening with key order kept, ligature-safe PDF words.
Quality pass 3 <- done: OCR for scanned PDFs (Apple Vision, per-word boxes,
  table lines found in pixels), PDF compress by real drawn size, Remove BG
  Clear/White/Cropped + edge cleanup, Accurate transcription setting
  (large-v3-turbo), end-to-end corpus tests (src/convert/corpus.rs).
Still to do (wait for the user): live ffmpeg tests (user runs last),
  TAURI_SIGNING_PRIVATE_KEY repo secret, demo GIF,
  High-quality upscale via CoreML (tract too slow for x4plus),
  OCR on Windows/Linux.
Later: folder drops, batch rename, screenshot -> text, chained conversions,
Photo Editor, local summaries.

## Commands
- `npm run tauri dev`   run the app
- `npm run check`       typecheck
- `cargo test` (in src-tauri)  Rust tests
- Rust is installed via Homebrew rustup: PATH needs /opt/homebrew/opt/rustup/bin
