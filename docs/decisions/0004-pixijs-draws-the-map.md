# 4. PixiJS draws the map, with our own shaders

Accepted, December 2026.

## Decision

The map is a WebGL canvas drawn by PixiJS 8. Each scope takes three draw calls: its blocks, its wires and its names.
Every block, wire segment and letter is a copy of one square, placed by our own small shaders.

Names use a distance field: the texture stores how far each point is from the outline of a letter. They stay sharp at
every zoom, and a scope's names are a single mesh instead of one object per name.

## Why

React Flow, the obvious choice for boxes and lines, ran at 20 frames per second with 2,000 blocks in view, or 41 with
empty boxes. PixiJS kept up with a 75 Hz display at 20,000.

In the real window, with a made-up map of 20,178 blocks all drawn at once, 95% of frames took at most 13.5 ms while
moving, zooming and reading, on a display that shows one every 13.3 ms. `cargo xtask frames` repeats this with a real
repository.

## Consequences

- The graphics card works in single precision, too coarse for a name inside a function inside a module. The camera
  therefore stays on the CPU in double precision, and the card only gets positions relative to it.
- A canvas is invisible to screen readers. The map will need an outline next to it that they can read.
- WebGPU has to wait. Our shaders exist for WebGL only.
