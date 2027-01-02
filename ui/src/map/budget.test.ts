import { expect, test } from 'vitest';
import { approach, LAST, lastInBudget, passesThrough, rankWires } from './budget';
import { NONE, type Tile } from './tile';

const withCounts = (...wires: [from: number, to: number, count: number][]) =>
  ({ wires: new Uint32Array(wires.flatMap((wire) => [...wire, 0])) }) as Tile;

test('wires are ranked over the whole map, the outer ones first among equals', () => {
  const outer = withCounts([0, 1, 5], [1, 2, 90]);
  const inner = withCounts([0, 1, 7], [NONE, 0, 100], [1, 0, 5]);
  expect(rankWires([outer, inner]).map((ranks) => [...ranks])).toEqual([
    [3, 1],
    [2, LAST, 4],
  ]);
});

test('a wire is on the screen if any part of it is', () => {
  // Along the top and down the right side of a square from 0 to 10.
  const tile = {
    wires: new Uint32Array([0, 1, 1, 1]),
    lines: new Int32Array([0, 0, 80, 0, 80, 0, 80, 80]),
    linesBefore: new Uint32Array([NONE, 0]),
  } as Tile;
  const isIn = (x: number, y: number, size = 2) =>
    passesThrough(tile, 0, { x, y, width: size, height: size });
  expect([isIn(4, -1), isIn(9, 4), isIn(-5, -5, 20)]).toEqual([true, true, true]);
  // The screen can also show only the empty middle, or what is outside.
  expect([isIn(4, 4), isIn(-4, 4), isIn(12, 4), isIn(4, 12)]).toEqual([false, false, false, false]);
});

test('at most 150 wires have full strength', () => {
  const ranks = (count: number) => Array.from({ length: count }, (_, i) => (count - i) * 10);
  expect(lastInBudget(ranks(149), 5000)).toBe(5000);
  // One more changes nothing yet, because all of them still have room.
  expect(lastInBudget(ranks(150), 5000)).toBe(1500);
  expect(lastInBudget(ranks(400), 5000)).toBe(1500);
});

test('the budget changes in small steps, but gets there', () => {
  for (const [from, to] of [
    [8000, 150],
    [150, 8000],
    [8000, 0],
    [0, 8000],
  ]) {
    const steps = [from];
    while (steps[steps.length - 1] !== to) {
      steps.push(approach(steps[steps.length - 1], to, 16));
      expect(steps.length).toBeLessThan(60);
    }
    const [low, high] = [Math.min(from, to), Math.max(from, to)];
    expect(steps.every((step) => step >= low && step <= high)).toBe(true);
    expect(steps.length).toBeGreaterThan(20);
  }
  // After a pause, it still starts with a small step.
  expect(approach(8000, 150, 60_000)).toBeGreaterThan(2000);
  expect(approach(150, 150, 16)).toBe(150);
});
