import { expect, test } from 'vitest';
import { follow, pathTo } from './path';
import { GROUP, type Tile } from './tile';

/**
 * Scopes that contain nothing but names, each given with the ids of its blocks. Those that end in `…` are
 * groups.
 */
function scopes(outline: Record<number, [parent: number | undefined, blocks: Record<number, string>]>) {
  const tiles = new Map<number, Tile>();
  for (const [id, [parent, blocks]] of Object.entries(outline)) {
    const names = Object.values(blocks).map((name) => new TextEncoder().encode(name));
    let end = 0;
    const tile = {
      id: Number(id),
      parent,
      ids: Uint32Array.from(Object.keys(blocks).map(Number)),
      styles: Uint32Array.from(Object.values(blocks).map((name) => (name.endsWith('…') ? GROUP : 0))),
      nameEnds: Uint32Array.from(names.map(({ length }) => (end += length))),
      text: Uint8Array.from(names.flatMap((name) => [...name])),
    };
    tiles.set(tile.id, tile as Tile);
  }
  return (id: number) => tiles.get(id);
}

test('a path leads to the same block after ids have changed', () => {
  const before = scopes({
    0: [undefined, { 1: 'core', 5: 'web' }],
    5: [0, { 6: 'add', 7: 'größe', 8: 'add' }],
    8: [5, { 9: 'inner' }],
  });
  const after = scopes({
    0: [undefined, { 1: 'api', 2: 'core', 10: 'web' }],
    10: [0, { 11: 'add', 12: 'add' }],
    12: [10, { 13: 'inner' }],
  });
  const [root, web, second] = [0, 5, 8].map((id) => before(id) as Tile);
  const target = after(0) as Tile;

  expect(follow([], target, after)).toBe(0);
  expect(follow(pathTo(root, 5, before), target, after)).toBe(10);
  // The second of two with the same name.
  expect(follow(pathTo(web, 8, before), target, after)).toBe(12);
  expect(follow(pathTo(second, 9, before), target, after)).toBe(13);
  // This one is gone.
  expect(follow(pathTo(web, 7, before), target, after)).toBeUndefined();
});

test('a path leads to the same block after groups have changed', () => {
  const plain = scopes({
    0: [undefined, { 1: 'App' }],
    1: [0, { 2: 'get', 3: 'add', 4: 'get' }],
    4: [1, { 5: 'inner' }],
  });
  const grouped = scopes({
    0: [undefined, { 1: 'App' }],
    1: [0, { 2: 'a…', 3: 'g…', 4: 'get' }],
    2: [1, { 5: 'add' }],
    3: [1, { 6: 'get' }],
    6: [3, { 7: 'inner' }],
  });
  const at = (tiles: typeof plain, id: number) => tiles(id) as Tile;

  expect(follow(pathTo(at(plain, 1), 3, plain), at(grouped, 0), grouped)).toBe(5);
  // One of the two is in a group. The order in the code is what counts.
  expect(follow(pathTo(at(plain, 1), 4, plain), at(grouped, 0), grouped)).toBe(6);
  expect(follow(pathTo(at(plain, 4), 5, plain), at(grouped, 0), grouped)).toBe(7);
  expect(follow(pathTo(at(grouped, 6), 7, grouped), at(plain, 0), plain)).toBe(5);
  expect(follow(pathTo(at(grouped, 3), 6, grouped), at(plain, 0), plain)).toBe(4);
  // Groups themselves can be found as long as they are there.
  expect(follow(pathTo(at(grouped, 1), 3, grouped), at(grouped, 0), grouped)).toBe(3);
  expect(follow(pathTo(at(grouped, 1), 3, grouped), at(plain, 0), plain)).toBeUndefined();
});
