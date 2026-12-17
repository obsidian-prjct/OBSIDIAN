# OBSIDIAN Integration Report

## Executive status

**Status: safe integration handoff produced; full production build is blocked by missing upstream workspace assets.**

Both supplied ZIP files were opened and integrity-checked. The source archive is
preserved as the authority for backend behavior and configuration. The UI archive
contains a standalone preview page and preview JavaScript rather than a replacement
component tree for the native frontend. The preview code explicitly labels important
behaviors as demos and simulates actions such as pipeline progress and path saving.
Those handlers were not connected to production controls.

The actual native app remains the primary application entry point (`index.html` →
`src/main.ts` → Tauri IPC → Rust). Existing Rust commands, config migration,
compatibility paths, localization, and tests were retained.

## What changed

- Updated the visible theme preset label from **Ember** to **Graphite**, retaining
  the legacy `ember` preset/backend identifier so saved configuration and Rust
  compatibility are not broken. Palette token values remain the supplied Graphite
  values.
- Added `public/branding/` and its logo installation instructions.
- Added a user-supplied logo image slot at `/branding/obsidian-logo.png` in the
  existing OBSIDIAN brand location.
- Added a graceful text-wordmark fallback when the image is missing or fails to load.
- Added a separate, soft CSS radial white glow behind the logo. The logo file is
  never altered and the glow is not baked into the asset.
- Added this report and Windows build/run instructions.

## Visual reference audit

The UI archive includes `obsidian-preview.html`, `src/obsidian-preview.css`, and
`src/obsidian-preview.js`. Its own reconstruction notes state that it is a separate
standalone preview and that the native app was intentionally left unchanged. The
preview script contains browser-session-only path state, demo toasts, simulated
pipeline progress, and other preview behaviors. It is not safe to mount that script
as the production UI. The source app already contains the real frontend, Archivo
fonts, Graphite token values, and the production shell; these were retained rather
than replacing the live UI with demo DOM and fake event handlers.

The UI archive's `src/palette.ts` was compared with the source version. The material
functional difference is the display name/tagline for the first preset; this was
applied while keeping the legacy `ember` identifier as the internal compatibility
key. The UI archive's `tsconfig.json` is non-strict; the source project's strict
TypeScript configuration was retained.

## Existing functionality and backend connections

The original frontend and backend implementations were preserved. The 30 registered
Tauri commands are:

- Bootstrap / hardware / paths / config: `bootstrap`, `hardware_info`, `check_path`,
  `save_config`.
- Settings and controls: `load_settings`, `save_settings`, `load_bindings`,
  `save_bindings`, `reset_bindings`.
- Game process and runtimes: `start_process`, `stop_process`, `runtime_status`,
  `install_runtimes`, `import_runtime`.
- Updates: `check_update`, `previous_releases`, `install_update`.
- Setup: `pc_checks`, `pc_fix`.
- Saves: `find_saves`, `import_saves`.
- Mods: `list_mods`, `check_mods_dir`, `toggle_mod`, `toggle_vise`,
  `toggle_vise_item`, `open_mods_folder`.
- Logs / paths / links: `open_logs`, `open_cache`, `open_link`.

The corresponding original frontend includes real launch/stop handling, setup and
path checks, persisted settings, key bindings, mod enumeration and toggles, runtime
status/install/import, update checking/install, console log viewing, and save
search/import. No preview-only behavior was wired into these command paths.

## Compatibility preserved

- Tauri product name remains `OBSIDIAN`.
- Tauri identifier remains `app.skuza.vodka`.
- Cargo binary target remains `obsidian-launcher` (Windows executable name
  `obsidian-launcher.exe`).
- Legacy executable recognition and migration code were not removed.
- Existing portable-mode marker/config behavior was not changed.
- Existing `launcher-config.json` persistence and data paths were not changed.
- Existing package scripts, pnpm lockfile, Cargo lockfile, Rust toolchain edition,
  strict TypeScript configuration, locale files, and tests were retained.
- Existing Tauri `bundle.active: false` setting was not changed.

## Validation performed

| Check | Result | Notes |
|---|---|---|
| Source ZIP integrity | Passed | `ZipFile.testzip()` returned no corrupt entry. |
| UI ZIP integrity | Passed | `ZipFile.testzip()` returned no corrupt entry. |
| Full archive inventory | Completed | Both archives enumerated; Windows-style source paths normalized during extraction. |
| Shared-file comparison | Completed | Source and UI files compared; differences documented above. |
| Tauri command inventory | Completed | 30 registered commands enumerated from `src-tauri/src/main.rs`. |
| `node --test tests/*.test.mjs` | Blocked / failed to start suites | Dependencies are not installed; `typescript` package is missing and Node cannot import `.ts` modules directly in this environment. No passing test result is claimed. |
| TypeScript check / Vite build | Not run | pnpm is not installed and Corepack could not download pnpm because registry network access is unavailable. |
| Rust tests / Tauri dev / release build | Not run | Rust/Cargo are unavailable in this environment; the supplied source ZIP also omits required sibling workspace assets. |
| GUI / IPC / Windows executable validation | Not run | No Windows desktop runtime or built executable available here. |

## Blocking source-package omissions

`src-tauri/build.rs` contains a compile-time include for:

```text
../../crates/larp-gpu/src/retired_shaders.rs
```

and scans:

```text
../../shaders/replace
```

Relative to the extracted project root, these resolve into sibling directories
`../crates/larp-gpu/src/retired_shaders.rs` and `../shaders/replace`. Neither
was included in the supplied archives. The compile-time `include!` means the
native Rust build cannot succeed from the supplied source tree alone. These files
are upstream shader/build inputs and were not replaced with guessed or empty files.

## Remaining limitations

1. The standalone preview layout was not fully transplanted into the live app.
   The archive provides preview HTML/CSS/JS rather than a reusable component
   implementation, and its JavaScript contains demo-only behaviors. A full visual
   port requires a deliberate redesign of the live `main.ts` rendering templates
   while preserving all current handlers and state transitions.
2. The logo itself was not supplied. Add the approved PNG at
   `launcher/public/branding/obsidian-logo.png`.
3. Native build and runtime validation require the missing sibling shader sources,
   pnpm dependencies, Rust toolchain, Windows build tools, and WebView2.
4. The current Tauri configuration disables bundling. `tauri build` may compile the
   executable but will not create an installer while `bundle.active` remains false.

## Build instructions

From the extracted project root in Windows PowerShell:

```powershell
corepack enable
corepack prepare pnpm@11 --activate
pnpm install --frozen-lockfile
pnpm test
pnpm build
pnpm tauri dev
pnpm tauri build
```

The package scripts are authoritative: `pnpm test` runs the Node test suite;
`pnpm build` runs `tsc --noEmit` followed by `vite build`; `pnpm tauri dev` starts
the Tauri development app; and `pnpm tauri build` invokes the Tauri release build.
Before the Rust commands, restore the two sibling workspace assets described above.

## Logo installation instructions

Copy the approved transparent PNG to:

```text
launcher/public/branding/obsidian-logo.png
```

The app loads it from `/branding/obsidian-logo.png`. If absent, the OBSIDIAN text
wordmark remains visible. The soft radial glow is a CSS effect in `src/shell.css`.
