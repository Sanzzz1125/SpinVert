# Third-party notices

Spinvert itself is MIT-licensed. Installers also ship these separate programs
and libraries, each under its own licence.

## FFmpeg (bundled as a separate executable)

Static build 6.1.1 from https://github.com/eugeneware/ffmpeg-static
(release `b6.1.1`). FFmpeg is licensed under the GNU GPL v3 in this
configuration (it includes libx264 and other GPL components). It runs as a
separate program that Spinvert starts; it is not linked into Spinvert.
Source code: https://ffmpeg.org/download.html and
https://github.com/eugeneware/ffmpeg-static. Licence: https://www.gnu.org/licenses/gpl-3.0.html

## PDFium

Build chromium/8125 from https://github.com/bblanchon/pdfium-binaries,
BSD 3-Clause / Apache 2.0 (see `pdfium/PDFIUM-LICENSE.txt` in the app bundle).

## LibreOffice (not bundled)

Office conversions use a LibreOffice installation if the user has one
(MPL 2.0). Spinvert does not include or redistribute it.

## Rust and JavaScript dependencies

See `src-tauri/Cargo.toml` and `package.json`. All are MIT, Apache 2.0, BSD
or similarly permissive licences.
