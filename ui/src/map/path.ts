import { nameOf, type Tile } from './tile';

/** One of the blocks in a scope: its name, and how many with the same name come before it. */
interface Step {
  name: string;
  before: number;
}

/**
 * The way from the outermost scope to a block. Unlike an id, it still leads there after the folder was
 * read again.
 */
export type Path = readonly Step[];

type TileOf = (id: number) => Tile | undefined;

export function stepTo(tile: Tile, block: number): Step {
  const name = nameOf(tile, block);
  let before = 0;
  for (let other = 0; other < block; other++) {
    before += Number(nameOf(tile, other) === name);
  }
  return { name, before };
}

/** The way to the container that a scope belongs to. */
export function pathTo(scope: Tile, tileOf: TileOf): Path {
  const path: Step[] = [];
  for (let tile = scope; tile.parent !== undefined; ) {
    const around = tileOf(tile.parent);
    if (!around) {
      break;
    }
    path.unshift(stepTo(around, around.ids.indexOf(tile.id)));
    tile = around;
  }
  return path;
}

/** The id of the block at the end of a path, or of the outermost container if the path is empty. */
export function follow(path: Path, root: Tile, tileOf: TileOf): number | undefined {
  let id = root.id;
  for (const { name, before } of path) {
    const tile = tileOf(id);
    let left = before;
    const next = tile?.ids.find((_, block) => nameOf(tile, block) === name && left-- === 0);
    if (next === undefined) {
      return undefined;
    }
    id = next;
  }
  return id;
}
