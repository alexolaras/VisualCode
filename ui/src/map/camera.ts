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

/** How much a flight zooms out on the way. People find this value the most pleasant. */
const RHO = Math.SQRT2;

/**
 * The way from one camera to another that is the easiest to follow. If the target is far away, it
 * zooms out until both ends are in view, and in again. This is "Smooth and efficient zooming and
 * panning" by van Wijk and Nuij.
 *
 * `cameraAt` takes a progress from 0 to 1. `length` says how much there is to see on the way.
 */
export function flight(from: Camera, to: Camera, screen: Size) {
  const [start, end] = [screen.width / from.zoom, screen.width / to.zoom];
  const [dx, dy] = [to.x - from.x, to.y - from.y];
  const distance = Math.hypot(dx, dy);
  if (distance < 1e-6 * Math.min(start, end)) {
    const cameraAt = (progress: number): Camera => {
      return { x: from.x, y: from.y, zoom: from.zoom * (to.zoom / from.zoom) ** progress };
    };
    return { cameraAt, length: Math.abs(Math.log(end / start)) / RHO };
  }
  const slope = (width: number, sign: number) =>
    (end ** 2 - start ** 2 + sign * RHO ** 4 * distance ** 2) / (2 * width * RHO ** 2 * distance);
  const first = -Math.asinh(slope(start, 1));
  const last = -Math.asinh(slope(end, -1));
  const cameraAt = (progress: number): Camera => {
    const at = first + (last - first) * progress;
    const moved = (start / RHO ** 2) * (Math.cosh(first) * Math.tanh(at) - Math.sinh(first));
    const width = (start * Math.cosh(first)) / Math.cosh(at);
    const share = moved / distance;
    return { x: from.x + dx * share, y: from.y + dy * share, zoom: screen.width / width };
  };
  return { cameraAt, length: (last - first) / RHO };
}
