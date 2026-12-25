import { expect, test } from 'vitest';
import { type Camera, flight, overview, pan, pointAt, zoomAt } from './camera';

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

test('a flight begins and ends where it should', () => {
  const far = { x: 0, y: 0, zoom: 0.1 };
  const near = { x: 3000, y: -2000, zoom: 200 };
  for (const [from, to] of [
    [far, near],
    [near, far],
    [far, { ...far, x: 500 }],
    [near, { ...near, zoom: 7 }],
    [near, { ...near, x: -1e5 }],
    [near, near],
  ]) {
    const { cameraAt, length } = flight(from, to, screen);
    expect(length).toBeGreaterThanOrEqual(0);
    for (const [camera, expected] of [
      [cameraAt(0), from],
      [cameraAt(1), to],
    ]) {
      expect(Math.abs(camera.x - expected.x) * expected.zoom).toBeLessThan(0.01);
      expect(Math.abs(camera.y - expected.y) * expected.zoom).toBeLessThan(0.01);
      expect(camera.zoom / expected.zoom).toBeCloseTo(1, 9);
    }
  }
});

test('the target of a flight never leaves the screen', () => {
  const near = { x: 3000, y: -2000, zoom: 200 };
  const { cameraAt } = flight({ x: 0, y: 0, zoom: 0.1 }, near, screen);
  for (let progress = 0; progress <= 1; progress += 0.05) {
    const { x, y, zoom } = cameraAt(progress);
    expect(Math.abs(near.x - x) * zoom).toBeLessThanOrEqual(screen.width / 2);
    expect(Math.abs(near.y - y) * zoom).toBeLessThanOrEqual(screen.height / 2);
  }
});

test('a flight to a place far away shows both ends on the way', () => {
  const [from, to] = [0, 50_000].map((x) => ({ x, y: 0, zoom: 2 }));
  const halfway = flight(from, to, screen).cameraAt(0.5);
  expect(halfway.x).toBeCloseTo(25_000);
  expect(50_000 * halfway.zoom).toBeLessThan(2 * screen.width);
  // To the next block, there is no need for that.
  const next = flight(from, { ...from, x: 100 }, screen).cameraAt(0.5);
  expect(next.zoom).toBeGreaterThan(1.9);
});
