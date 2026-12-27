import type { FrameReport } from './generated/FrameReport';
import type { ViewReport } from './generated/ViewReport';
import { type Camera, overview } from './map/camera';
import type { MapView } from './map/map-view';
import { countBlocks, countWires } from './map/tile';

const SECONDS = 4;

/** Moves the camera around for a while and measures how evenly frames come out. */
export async function checkFrames(view: MapView, blocksMs: number, wiresMs: number): Promise<FrameReport> {
  const { scopes, screen } = view;
  const { width, height } = scopes[0].tile;
  const whole = overview({ x: 0, y: 0, width, height }, screen);
  const wave = (progress: number, times: number) => Math.sin(progress * times * 2 * Math.PI);

  // The scope with the most blocks, close enough to read their names easily.
  const largest = scopes.reduce((a, b) => (b.tile.styles.length > a.tile.styles.length ? b : a));
  const near = 0.75 / largest.scale;
  const center: Camera = {
    x: largest.x + (largest.tile.width * largest.scale) / 2,
    y: largest.y + (largest.tile.height * largest.scale) / 2,
    zoom: near,
  };

  // The one with the most code.
  const detailed = scopes.reduce((a, b) => (b.leaves.length > a.leaves.length ? b : a));
  const close = 2.5 / detailed.scale;
  const middle = {
    x: detailed.x + (detailed.tile.width * detailed.scale) / 2,
    y: detailed.y + (detailed.tile.height * detailed.scale) / 2,
  };

  const views = [
    await ride(view, 'whole map', (t) => ({
      x: whole.x + (wave(t, 1) * 0.1 * screen.width) / whole.zoom,
      y: whole.y + (wave(t, 2) * 0.1 * screen.height) / whole.zoom,
      zoom: whole.zoom * (1 + 0.15 * wave(t, 1.5)),
    })),
    // Down into it and out again, through every level.
    await ride(view, 'zooming', (t) => {
      const depth = (1 - Math.cos(t * 2 * Math.PI)) / 2;
      const mix = (from: number, to: number, share: number) => from + (to - from) * share;
      const zoom = whole.zoom * (near / whole.zoom) ** depth;
      // Move sideways less the closer it gets, so that the target stays in view.
      const share = 1 - ((1 - depth) * whole.zoom) / zoom;
      return { x: mix(whole.x, center.x, share), y: mix(whole.y, center.y, share), zoom };
    }),
    // Across it and its neighbours, whose names have to be written on the way.
    await ride(view, 'reading', (t) => ({
      x: center.x + (t * 4 * screen.width) / near,
      y: center.y + (wave(t, 1) * 0.5 * screen.height) / near,
      zoom: near,
    })),
    // So close that all of them show their code.
    await ride(view, 'code', (t) => ({
      x: middle.x + ((t - 0.5) * 3 * screen.width) / close,
      y: middle.y + (wave(t, 1) * 0.5 * screen.height) / close,
      zoom: close * (1 + 0.1 * wave(t, 2)),
    })),
  ];

  const sum = (count: (scope: (typeof scopes)[number]) => number) =>
    scopes.reduce((n, scope) => n + count(scope), 0);
  return {
    blocks: sum((scope) => countBlocks(scope.tile)),
    wires: sum((scope) => countWires(scope.tile)),
    blocksMs,
    wiresMs,
    views,
    renderer: graphicsCard(view.canvas),
    canvas: `${view.canvas.width}x${view.canvas.height}`,
  };
}

async function ride(
  view: MapView,
  name: string,
  cameraAt: (progress: number) => Camera,
): Promise<ViewReport> {
  const times: number[] = [];
  const work: number[] = [];
  const start = await nextFrame();
  for (let now = start; now - start < SECONDS * 1000; now = await nextFrame()) {
    times.push(now);
    const before = performance.now();
    view.camera = cameraAt((now - start) / (SECONDS * 1000));
    view.draw();
    work.push(performance.now() - before);
  }
  const intervals = times.slice(1).map((time, i) => time - times[i]);
  return {
    name,
    frames: intervals.length,
    medianMs: percentile(intervals, 0.5),
    p95Ms: percentile(intervals, 0.95),
    p99Ms: percentile(intervals, 0.99),
    worstMs: percentile(intervals, 1),
    workP95Ms: percentile(work, 0.95),
  };
}

const nextFrame = () => new Promise<number>((resolve) => requestAnimationFrame(resolve));

export function percentile(values: readonly number[], share: number): number {
  const sorted = [...values].sort((a, b) => a - b);
  return sorted[Math.max(0, Math.ceil(share * sorted.length) - 1)] ?? 0;
}

function graphicsCard(canvas: HTMLCanvasElement): string {
  const gl = canvas.getContext('webgl2');
  const info = gl?.getExtension('WEBGL_debug_renderer_info');
  return gl && info ? String(gl.getParameter(info.UNMASKED_RENDERER_WEBGL)) : 'unknown';
}
