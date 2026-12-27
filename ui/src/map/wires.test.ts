import { expect, test } from 'vitest';
import { PIN, WIRE, WIRE_IN, WIRE_OUT, WIRE_OUTSIDE } from './palette';
import { NONE, type Tile } from './tile';
import { allStrokes, type Strokes, tracedStrokes } from './wires';

// Block 0 has wires to blocks 1 and 2, which part at (10, 0). Block 2 has one to block 0.
const tile = {
  wires: new Uint32Array([0, 1, 4, 1, 0, 2, 12, 2, 2, 0, 1, 3]),
  lines: new Int32Array([0, 0, 80, 0, 80, 0, 80, 40, 80, 0, 160, 0, 160, 80, 0, 80]),
  linesBefore: new Uint32Array([NONE, 0, 0, NONE]),
} as Tile;

// Two references come in from the left to block 0, and four go out on the right. The second wire
// begins at the pin, because others could share it there.
const between = {
  wires: new Uint32Array([NONE, 0, 2, 0, 0, NONE, 4, 1]),
  lines: new Int32Array([-80, 0, 0, 0, 240, 0, 160, 0]),
  linesBefore: new Uint32Array([NONE, NONE]),
} as Tile;

const parts = ({ segments, widths, colors }: Strokes) =>
  widths.map((width, i) => ({
    segment: segments.slice(i * 4, i * 4 + 4),
    width,
    color: colors.slice(i * 4, i * 4 + 4),
  }));

test('wires that share a line are one stroke, with a dot where they part', () => {
  expect(parts(allStrokes(tile))).toEqual([
    { segment: [0, 0, 10, 0], width: 3, color: WIRE },
    { segment: [10, 0, 10, 0], width: 6, color: WIRE },
    { segment: [10, 0, 10, 5], width: 2, color: WIRE },
    { segment: [10, 0, 20, 0], width: 1 + Math.log2(12) / 2, color: WIRE },
    { segment: [20, 10, 0, 10], width: 1, color: WIRE },
  ]);
});

test('a reference that is traced has all of its lines, and only those', () => {
  const traced = [
    { scope: 7, wire: 0, count: 1, isIn: false },
    { scope: 7, wire: 2, count: 1, isIn: true },
  ];
  expect(parts(tracedStrokes(tile, traced))).toEqual([
    { segment: [20, 10, 0, 10], width: 1, color: WIRE_IN },
    { segment: [0, 0, 10, 0], width: 1, color: WIRE_OUT },
    { segment: [10, 0, 10, 5], width: 1, color: WIRE_OUT },
  ]);
});

test('there is a pin where wires pass through the side of the container', () => {
  expect(parts(allStrokes(between))).toEqual([
    { segment: [-10, 0, 0, 0], width: 1.5, color: WIRE_OUTSIDE },
    { segment: [30, 0, 20, 0], width: 2, color: WIRE_OUTSIDE },
    { segment: [-10, 0, -10, 0], width: 8.5, color: PIN },
    { segment: [30, 0, 30, 0], width: 9, color: PIN },
  ]);
  const traced = [{ scope: 7, wire: 1, count: 1, isIn: false }];
  expect(parts(tracedStrokes(between, traced)).map(({ segment }) => segment)).toEqual([
    [30, 0, 20, 0],
    [30, 0, 30, 0],
  ]);
});
