import { expect, test } from 'vitest';
import { WIRE, WIRE_IN, WIRE_OUT } from './palette';
import { NONE, type Tile } from './tile';
import { strokes } from './wires';

// Block 0 has wires to blocks 1 and 2, which part at (10, 0). Block 2 has one to block 0.
const tile = {
  wires: new Uint32Array([0, 1, 4, 1, 0, 2, 12, 2, 2, 0, 1, 3]),
  lines: new Int32Array([0, 0, 80, 0, 80, 0, 80, 40, 80, 0, 160, 0, 160, 80, 0, 80]),
  linesBefore: new Uint32Array([NONE, 0, 0, NONE]),
} as Tile;

const parts = (only?: number) => {
  const { segments, widths, colors } = strokes(tile, only);
  return widths.map((width, i) => ({
    segment: segments.slice(i * 4, i * 4 + 4),
    width,
    color: colors.slice(i * 4, i * 4 + 4),
  }));
};

test('wires that share a line are one stroke, with a dot where they part', () => {
  expect(parts()).toEqual([
    { segment: [0, 0, 10, 0], width: 3, color: WIRE },
    { segment: [10, 0, 10, 0], width: 6, color: WIRE },
    { segment: [10, 0, 10, 5], width: 2, color: WIRE },
    { segment: [10, 0, 20, 0], width: 1 + Math.log2(12) / 2, color: WIRE },
    { segment: [20, 10, 0, 10], width: 1, color: WIRE },
  ]);
});

test('the wires of one block have all of their lines, and only those', () => {
  expect(parts(1)).toEqual([
    { segment: [0, 0, 10, 0], width: 2, color: WIRE_IN },
    { segment: [10, 0, 10, 5], width: 2, color: WIRE_IN },
  ]);
  expect(parts(0).map(({ color }) => color)).toEqual([WIRE_IN, WIRE_OUT, WIRE_OUT, WIRE_OUT, WIRE_OUT]);
});
