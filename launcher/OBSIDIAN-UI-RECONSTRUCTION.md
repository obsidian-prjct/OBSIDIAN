# OBSIDIAN UI Reconstruction

The uploaded `obsidian.html` interface has been reconstructed as a standalone Vite page inside the existing OBSIDIAN project.

## Preview

Run `npm install` and `npm run dev`, then open `/obsidian-preview.html`.

## Files added

- `obsidian-preview.html` — standalone page entry for the supplied UI.
- `src/obsidian-preview.css` — extracted styles, preserving the original CSS rules and responsive breakpoints.
- `src/obsidian-preview.js` — extracted interactions and page behavior from the supplied HTML.

## Existing application preserved

The original `index.html`, `src/main.ts`, Tauri integration, existing styles, localization, and project configuration are retained unchanged. The preview is kept separate so the supplied demo UI does not replace or break the native launcher's existing backend-connected application.

## Notes

The supplied HTML itself labels several behaviors as preview/demo behavior (for example pipeline preload and update checking). Those behaviors remain preview simulations and are not represented as native backend functionality. Google Fonts are loaded from Google Fonts when network access is available; local fallback fonts remain in the CSS.
