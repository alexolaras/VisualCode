import { GROUP, nameOf, type Tile } from './tile';

/** One of the blocks in a container: its name, and how many with the same name come before it. */
interface Step {
  name: string;
  before: number;
}

/**
 * The way from the outermost container to a block. Unlike an id, it still leads there after the folder
 * was read again.
 *
 * It does not say which group a block is in. The same code can get other groups.
 */
export type Path = readonly Step[];

type TileOf = (id: number) => Tile | undefined;

interface Block {
  id: number;
  name: string;
}

/** The blocks in a container, its groups, and the blocks in those, in the order of the code. */
function contentsOf(container: Tile | undefined, tileOf: TileOf): Block[] {
  const contents = [...(container?.ids ?? [])].flatMap((id, block) => {
    const entry = { id, name: nameOf(container as Tile, block) };
    return container?.styles[block] === GROUP ? [entry, ...contentsOf(tileOf(id), tileOf)] : entry;
  });
  return contents.sort((a, b) => a.id - b.id);
}

/** The way to a block in a scope. */
export function pathTo(scope: Tile, id: number, tileOf: TileOf): Path {
  const around = scope.parent === undefined ? undefined : tileOf(scope.parent);
  if (around?.styles[around.ids.indexOf(scope.id)] === GROUP) {
    return pathTo(around, id, tileOf);
  }
  const contents = contentsOf(scope, tileOf);
  const at = contents.findIndex((block) => block.id === id);
  const { name } = contents[at];
  const before = contents.slice(0, at).filter((block) => block.name === name).length;
  return [...(around ? pathTo(around, scope.id, tileOf) : []), { name, before }];
}

/** The id of the block at the end of a path, or of the outermost container if the path is empty. */
export function follow(path: Path, root: Tile, tileOf: TileOf): number | undefined {
  let id: number | undefined = root.id;
  for (const { name, before } of path) {
    const contents: Block[] = id === undefined ? [] : contentsOf(tileOf(id), tileOf);
    id = contents.filter((block) => block.name === name)[before]?.id;
  }
  return id;
}
