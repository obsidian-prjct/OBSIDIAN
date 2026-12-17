# OBSIDIAN Launcher — integration handoff

This package preserves the native Tauri application and its real Rust-backed
frontend. The standalone UI reconstruction was audited as a visual reference;
its preview-only JavaScript was deliberately not made the application runtime
because it contains simulated setup, pipeline, update, and telemetry behavior.

## Build prerequisites

- Windows 10/11 x64
- Node.js compatible with Vite 7 (Node 20.19+ or 22.12+)
- Corepack and pnpm 11 (the workspace includes pnpm 11 `allowBuilds` policy)
- Rust stable with the Windows MSVC target and the Rust 2024 edition toolchain
- Microsoft C++ Build Tools (MSVC) and Windows SDK
- Microsoft Edge WebView2 Runtime
- The sibling monorepo assets described under **Important source-package limitation**

## Windows PowerShell

Run from the extracted project directory (the directory containing `package.json`):

```powershell
corepack enable
corepack prepare pnpm@11 --activate
pnpm install --frozen-lockfile
pnpm test
pnpm build
pnpm tauri dev
pnpm tauri build
```

The scripts are taken from `package.json`: `test` runs `node --test tests/*.test.mjs`,
`build` runs `tsc --noEmit && vite build`, and `tauri` invokes the Tauri CLI.
The Tauri config currently has `bundle.active` set to `false`; the release
executable is expected at `src-tauri/target/release/obsidian-launcher.exe` when
the Rust build completes. This project configuration does not produce an MSI/NSIS
installer unless bundling is deliberately enabled in a separately reviewed change.

## Logo installation

Place the approved logo at:

```text
launcher/public/branding/obsidian-logo.png
```

Here `launcher` means the extracted project directory. Vite serves that file as
`/branding/obsidian-logo.png`. If the file is absent or fails to load, the
launcher keeps its text OBSIDIAN wordmark. The glow is a separate CSS radial
gradient and is not baked into the PNG.

## Important source-package limitation

The supplied source ZIP is not a self-contained Rust workspace. Its
`src-tauri/build.rs` includes `../../crates/larp-gpu/src/retired_shaders.rs`
and scans `../../shaders/replace`. Those sibling paths resolve relative to the
project root's parent. Neither sibling tree is present in either supplied ZIP.
Restore the original sibling `crates/larp-gpu` source and `shaders/replace`
assets at those expected relative locations before attempting a native Rust /
Tauri build. They were not fabricated or replaced with empty stubs.

See `OBSIDIAN-INTEGRATION-REPORT.md` for the audit, command inventory, validation
results, and limitations.
