# Spinvert

Offline file converter that lives on your desktop as a single glass circle.
Drag files onto it, a ring of formats opens, aim at one, let go. The result is
saved next to the original. No uploads, no accounts, no telemetry.

> Work in progress. See the roadmap in [CLAUDE.md](CLAUDE.md#build-phases-commit-after-each).

## Run from source

Requires Node 20+, Rust 1.85+ and, on macOS, Xcode Command Line Tools.

```sh
npm install
npm run tauri dev
```

`Cmd/Ctrl+Shift+K` shows or hides the circle. Quit from the menu bar icon.

## License

MIT
