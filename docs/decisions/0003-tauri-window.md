# 3. The window is Tauri, with a TypeScript UI

Accepted, December 2026.

## Decision

The desktop app is a thin Tauri 2 shell. The UI is TypeScript, with React for panels. The map itself is not React.

## Why

Tauri uses the browser engine that Windows already has, so the program stays small, and its native side is Rust like
the engine. Text editing, input methods and accessibility come with the browser. In egui or GPUI we would have to
build them.

The risk was moving map data into the web view quickly enough. Measured on Windows: 1.2 MB, a scene with 20,178
blocks, arrives and is decoded in about 100 ms, as raw bytes in messages of 256 KB.

## Consequences

- On Linux, Tauri uses WebKitGTK, which can be slow at WebGL. The plan there is to serve the same UI to the user's
  browser until Tauri's Chromium runtime is stable.
- `typescript-eslint` does not support TypeScript 7 yet, so Biome checks and formats the UI code.
- If Tauri lets us down, Electron can host the same UI. The engine would not change.
