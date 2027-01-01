import { expect, test } from 'vitest';
import { openness } from './opening';

/** What it looks like in each picture until nothing changes any more. */
function until(size: number, before: number): number[] {
  const steps = [before];
  for (let last = Number.NaN; last !== steps[steps.length - 1]; ) {
    last = steps[steps.length - 1];
    steps.push(openness(size, last, 16));
    expect(steps.length).toBeLessThan(12);
  }
  return steps.slice(0, -1);
}

test('a container is open or closed as soon as nothing moves, whatever its size', () => {
  for (let size = 100; size < 250; size++) {
    for (const before of [0, 0.3, 0.5, 0.7, 1]) {
      const steps = until(size, before);
      expect([0, 1]).toContain(steps[steps.length - 1]);
      // It never turns around on the way.
      const sorted = [...steps].sort((a, b) => a - b);
      expect([sorted, sorted.toReversed()]).toContainEqual(steps);
    }
    expect([0, 1]).toContain(openness(size, undefined, 16));
  }
});

test('it takes a moment to open and to close', () => {
  expect(until(300, 0).length).toBe(9);
  expect(until(50, 1).length).toBe(9);
  // After a pause, it still starts with a small step.
  expect(openness(300, 0, 60_000)).toBeLessThan(0.3);
  // One that comes into view is open already.
  expect(openness(300, undefined, 16)).toBe(1);
});

test('small movements do not open and close it again and again', () => {
  const opened = Array.from({ length: 200 }, (_, size) => openness(size, 0, 16) > 0).indexOf(true);
  const closed = Array.from({ length: 200 }, (_, size) => openness(size, 1, 16) === 1).indexOf(true);
  expect(closed / opened).toBeCloseTo(0.85, 1);
  // Between the two, one that is about to open or close goes to where it is closer to.
  const middle = (opened + closed) / 2;
  expect([0.4, 0.6].map((before) => until(middle, before).pop())).toEqual([0, 1]);
});
