import { expect, test } from 'vitest';
import { between, type Camera, overview, pan, pointAt, zoomAt } from './camera';

const screen = { width: 1000, height: 600 };

/** The map position under a point on the screen. */
const under = (camera: Camera, x: number, y: number) => pointAt(camera, screen, x, y);

test('zooming keeps the point under the cursor in place', () => {
  let camera = overview({ x: 0, y: 0, width: 5000, height: 4000 }, screen);
  const before = under(camera, 130, 470);
  for (let i = 0; i < 40; i++) {
    camera = zoomAt(camera, screen, 130, 470, 1.2, 1e6);
  }
  const after = under(camera, 130, 470);
  expect(after.x).toBeCloseTo(before.x, 9);
  expect(after.y).toBeCloseTo(before.y, 9);
});

test('zooming stops at the limit without drifting', () => {
  const camera = { x: 10, y: 20, zoom: 50 };
  expect(zoomAt(camera, screen, 0, 0, 2, 50)).toEqual(camera);
});

test('the map follows the hand', () => {
  const camera = { x: 100, y: 100, zoom: 2 };
  expect(under(pan(camera, 30, -10), 530, 290)).toEqual(under(camera, 500, 300));
});

test('fits an area into the middle of the screen', () => {
  const camera = overview({ x: 100, y: 0, width: 2000, height: 100 }, screen);
  expect(camera.zoom).toBeCloseTo(0.47);
  expect(under(camera, 500, 300)).toEqual({ x: 1100, y: 50 });
});

test('a flight begins and ends where it should, and keeps its target on the screen', () => {
  const far = { x: 0, y: 0, zoom: 0.1 };
  const near = { x: 3000, y: -2000, zoom: 200 };
  for (const [from, to] of [
    [far, near],
    [near, far],
    [far, { ...far, x: 500 }],
  ]) {
    for (const [camera, expected] of [
      [between(from, to, 0), from],
      [between(from, to, 1), to],
    ]) {
      expect(camera.x).toBeCloseTo(expected.x);
      expect(camera.y).toBeCloseTo(expected.y);
      expect(camera.zoom).toBeCloseTo(expected.zoom);
    }
  }
  for (let progress = 0; progress <= 1; progress += 0.05) {
    const { x, y, zoom } = between(far, near, progress);
    expect(Math.abs(near.x - x) * zoom).toBeLessThanOrEqual(screen.width / 2);
    expect(Math.abs(near.y - y) * zoom).toBeLessThanOrEqual(screen.height / 2);
  }
});
