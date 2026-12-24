export interface Size {
  width: number;
  height: number;
}

/**
 * What part of the map is on the screen.
 *
 * Positions are in root coordinates and in double precision. The graphics card
 * only has single precision, which is too coarse for a name inside a function
 * inside a module, so it only ever sees positions relative to the camera.
 */
export interface Camera {
  /** The point in the middle of the screen. */
  x: number;
  y: number;
  /** Screen pixels per unit of the root scope. */
  zoom: number;
}

export interface Area extends Size {
  x: number;
  y: number;
}

export const MIN_ZOOM = 0.02;

/** Shows all of an area, with a little space around it. */
export function overview(area: Area, screen: Size): Camera {
  const zoom = 0.94 * Math.min(screen.width / area.width, screen.height / area.height);
  return { x: area.x + area.width / 2, y: area.y + area.height / 2, zoom };
}

export function pan(camera: Camera, dx: number, dy: number): Camera {
  return { ...camera, x: camera.x - dx / camera.zoom, y: camera.y - dy / camera.zoom };
}

/** Zooms while the point under the cursor stays where it is. */
export function zoomAt(
  camera: Camera,
  screen: Size,
  x: number,
  y: number,
  factor: number,
  maxZoom: number,
): Camera {
  const zoom = Math.min(maxZoom, Math.max(MIN_ZOOM, camera.zoom * factor));
  const [fromCenterX, fromCenterY] = [x - screen.width / 2, y - screen.height / 2];
  return {
    x: camera.x + fromCenterX / camera.zoom - fromCenterX / zoom,
    y: camera.y + fromCenterY / camera.zoom - fromCenterY / zoom,
    zoom,
  };
}

/** The point of the map under a point on the screen. */
export function pointAt(camera: Camera, screen: Size, x: number, y: number) {
  return {
    x: camera.x + (x - screen.width / 2) / camera.zoom,
    y: camera.y + (y - screen.height / 2) / camera.zoom,
  };
}

/**
 * A stop on the way from one camera to another, for `progress` from 0 to 1.
 *
 * The closer it is to the map, the less it moves sideways, so the target never leaves the screen
 * while zooming in on it.
 */
export function between(from: Camera, to: Camera, progress: number): Camera {
  const ratio = to.zoom / from.zoom;
  const zoom = from.zoom * ratio ** progress;
  const share = Math.abs(ratio - 1) < 1e-6 ? progress : (1 - from.zoom / zoom) / (1 - 1 / ratio);
  return { x: from.x + (to.x - from.x) * share, y: from.y + (to.y - from.y) * share, zoom };
}
