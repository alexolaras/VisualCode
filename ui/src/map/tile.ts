/**
 * One scope: the blocks inside a container and the wires between them.
 *
 * The arrays are views into the message, so reading a tile copies nothing.
 */
export interface Tile {
  /** The container. */
  id: number;
  /** The scope in which the container is one of the blocks. */
  parent: number | undefined;
  /** Where the inner canvas lies in the parent scope, and how much smaller it is drawn. */
  x: number;
  y: number;
  scale: number;
  /** Size of the inner canvas, in its own coordinates. */
  width: number;
  height: number;
  /** x, y, width, height of each block. */
  rects: Int32Array;
  /** Height of the strip at the top of each block that holds its name. */
  titles: Int32Array;
  styles: Uint32Array;
  /** The id of each block. If it has contents, they are in the tile with that id. */
  ids: Uint32Array;
  /**
   * from, to, count of each wire, and the last of its lines. If from or to is NONE, that end is
   * outside of the container, and the wire goes on from there in the parent scope.
   */
  wires: Uint32Array;
  /** x and y of the start and the end of each line, in units of 1 / FINE. */
  lines: Int32Array;
  /** The line that ends where each line starts, or NONE. It always comes first. */
  linesBefore: Uint32Array;
  /** Where the name of each block ends in `text`. */
  nameEnds: Uint32Array;
  /** The same for its signature. All of them come after all names. */
  signatureEnds: Uint32Array;
  text: Uint8Array;
}

/** The style of blocks that only put others together. The code knows nothing about them. */
export const GROUP = 8;

/** Wires can be closer together than whole units allow. */
export const FINE = 8;
/** Where there is no line or block to refer to. */
export const NONE = 0xffffffff;

const MAGIC = 0x35544c50; // "PLT5"
const HEADER = 64;

/** Reads all tiles in a message. The format is described at `Tile::encode` in plat-model. */
export function readTiles(message: ArrayBuffer): Tile[] {
  const view = new DataView(message);
  const tiles: Tile[] = [];
  let start = 0;
  while (start < message.byteLength) {
    const word = (offset: number) => view.getUint32(start + offset, true);
    const real = (offset: number) => view.getFloat64(start + offset, true);
    if (word(0) !== MAGIC) {
      throw new Error(`no tile at byte ${start} of the message`);
    }
    const parent = word(12);
    const blocks = word(48);
    const wires = word(52);
    const lines = word(60);
    let at = start + HEADER;
    const next = (bytes: number) => {
      at += bytes;
      return at - bytes;
    };
    tiles.push({
      id: word(8),
      parent: parent === NONE ? undefined : parent,
      x: real(16),
      y: real(24),
      scale: real(32),
      width: word(40),
      height: word(44),
      rects: new Int32Array(message, next(blocks * 16), blocks * 4),
      titles: new Int32Array(message, next(blocks * 4), blocks),
      styles: new Uint32Array(message, next(blocks * 4), blocks),
      ids: new Uint32Array(message, next(blocks * 4), blocks),
      nameEnds: new Uint32Array(message, next(blocks * 4), blocks),
      signatureEnds: new Uint32Array(message, next(blocks * 4), blocks),
      wires: new Uint32Array(message, next(wires * 16), wires * 4),
      lines: new Int32Array(message, next(lines * 16), lines * 4),
      linesBefore: new Uint32Array(message, next(lines * 4), lines),
      text: new Uint8Array(message, at, word(56)),
    });
    start += word(4);
  }
  return tiles;
}

/** How many blocks a scope has that stand for something in the code. */
export function countBlocks({ styles }: Tile): number {
  return styles.reduce((count, style) => count + Number(style !== GROUP), 0);
}

/** How many wires a scope has between its blocks. The others only go on with one that counts elsewhere. */
export function countWires({ wires }: Tile): number {
  let count = 0;
  for (let wire = 0; wire < wires.length; wire += 4) {
    count += Number(wires[wire] !== NONE && wires[wire + 1] !== NONE);
  }
  return count;
}

const utf8 = new TextDecoder();

export function nameOf(tile: Tile, block: number): string {
  const start = block === 0 ? 0 : tile.nameEnds[block - 1];
  return utf8.decode(tile.text.subarray(start, tile.nameEnds[block]));
}

/** What the code says after the name, such as `(id: string): Promise<User>`. Often empty. */
export function signatureOf({ nameEnds, signatureEnds, text }: Tile, block: number): string {
  const start = block === 0 ? nameEnds[nameEnds.length - 1] : signatureEnds[block - 1];
  return utf8.decode(text.subarray(start, signatureEnds[block]));
}
