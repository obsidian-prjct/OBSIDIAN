# OBSIDIAN logo asset

Place the user's approved logo image at `public/branding/obsidian-logo.png`.
Vite serves it at `/branding/obsidian-logo.png`. The launcher detects a missing
image and retains the text wordmark, so development and builds do not require
the logo. The soft white radial glow is rendered separately in `src/shell.css`.

Recommended source: transparent PNG with a clean alpha edge. The application
does not recolor, crop, or bake effects into the image.
