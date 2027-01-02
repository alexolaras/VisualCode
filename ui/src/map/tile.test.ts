/// <reference types="node" />
import { readFileSync } from 'node:fs';
import { expect, test } from 'vitest';
import { countWires, NONE, nameOf, readTiles, signatureOf } from './tile';

// Written by the Rust side, in crates/plat-model/tests/scene.rs.
const bytes = readFileSync(new URL('../../../fixtures/scene/tiles.bin', import.meta.url));
const message = bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);

test('reads what the engine writes', () => {
  const [first, second, ...rest] = readTiles(message);
  expect(rest).toEqual([]);

  expect(first).toMatchObject({ id: 7, parent: undefined, x: 0, y: 0, scale: 1, width: 432, height: 40 });
  expect([...first.rects]).toEqual([0, -8, 184, 40, 248, -8, 184, 40]);
  expect([...first.titles]).toEqual([32, 32]);
  expect([...first.styles]).toEqual([1, 2]);
  expect([...first.ids]).toEqual([8, 9]);
  expect([...first.wires]).toEqual([NONE, 0, 2, 2, 0, 1, 3, 1]);
  expect(countWires(first)).toBe(1);
  expect([...first.lines]).toEqual([1472, 96, 1601, 96, 1601, 96, 1984, 96, -96, 96, 0, 96]);
  expect([...first.linesBefore]).toEqual([NONE, 0, NONE]);
  expect([nameOf(first, 0), nameOf(first, 1)]).toEqual(['main', 'größe→']);
  expect([signatureOf(first, 0), signatureOf(first, 1)]).toEqual(['', '(π: number)']);

  expect(second).toMatchObject({ id: 8, parent: 7, x: 12.5, y: 30.25, scale: 0.1 });
  expect(second.wires).toHaveLength(0);
  expect(second.lines).toHaveLength(0);
  expect(nameOf(second, 0)).toBe('');
  expect(signatureOf(second, 0)).toBe(': string');
});

test('refuses a message that is out of step', () => {
  expect(() => readTiles(message.slice(4))).toThrow('no tile at byte 0');
});
