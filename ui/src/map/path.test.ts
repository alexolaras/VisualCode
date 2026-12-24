import { expect, test } from 'vitest';
import { follow, pathTo, stepTo } from './path';
import type { Tile } from './tile';

/** Scopes that contain nothing but names, each given with the ids of its blocks. */
function scopes(outline: Record<number, [parent: number | undefined, blocks: Record<number, string>]>) {
  const tiles = new Map<number, Tile>();
  for (const [id, [parent, blocks]] of Object.entries(outline)) {
    const names = Object.values(blocks).map((name) => new TextEncoder().encode(name));
    let end = 0;
    const tile = {
      id: Number(id),
      parent,
      ids: Uint32Array.from(Object.keys(blocks).map(Number)),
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

  expect(pathTo(root, before)).toEqual([]);
  expect(follow([], target, after)).toBe(0);
  expect(follow(pathTo(web, before), target, after)).toBe(10);
  // The second of two with the same name.
  expect(follow(pathTo(second, before), target, after)).toBe(12);
  expect(follow([...pathTo(second, before), stepTo(second, 0)], target, after)).toBe(13);
  // This one is gone.
  expect(follow([...pathTo(web, before), stepTo(web, 1)], target, after)).toBeUndefined();
});
