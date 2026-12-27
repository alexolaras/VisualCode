import { fitLabel, linesOf, placeLabel } from './label';
import type { Letters } from './letters';
import { nameOf, signatureOf, type Tile } from './tile';

/** Letters to draw. Each has one entry in every list. */
export interface Writing {
  /** x, y, width and height. */
  rects: number[];
  /** Its place in the atlas. */
  cells: number[];
  /** Font size, and what `aLook` in the shader says about contents. */
  looks: number[];
}

/** All lengths up to here are shares of the title of the block. Height of a name: */
const NAME = 1 / 2;
const LEFT = 5 / 16;
const NAME_TOP = 9 / 32;
/** A name makes room for the signature below it. That way, even the lowest blocks can have both. */
const RAISED_NAME_TOP = 5 / 32;
const SIGNATURE = 9 / 32;
const SIGNATURE_TOP = 22 / 32;
/** From one line of a signature to the next, as a share of its font size. */
const LINE = 1.2;
/** A signature next to a name is left out if there is no room for this many letters. */
const FEWEST_LETTERS = 8;

/** As long as a container is closed, its name fills this much of its width and height. */
const LABEL_WIDTH = 0.84;
const LABEL_HEIGHT = 0.6;
/** But it is never larger than this, as a share of the height. */
const LARGEST_LABEL = 0.24;

/** The size of the largest letters in the names of a scope. */
export function largestName({ titles, rects }: Tile): number {
  // A block without contents has only its title. Any label is smaller than this.
  return titles.reduce(
    (largest, title, block) => Math.max(largest, title * NAME, rects[block * 4 + 3] * LARGEST_LABEL),
    0,
  );
}

/** The same for its signatures. Zero if there are none. */
export function largestSignature({ titles, signatureEnds, nameEnds }: Tile): number {
  const start = (block: number) => signatureEnds[block - 1] ?? nameEnds[nameEnds.length - 1];
  return titles.reduce(
    (largest, title, block) =>
      signatureEnds[block] > start(block) ? Math.max(largest, title * SIGNATURE) : largest,
    0,
  );
}

/** Writes the names of all blocks. `contents` has the size of what is inside each, if anything. */
export function writeNames(tile: Tile, contents: ReadonlyMap<number, number>, letters: Letters): Writing {
  const writing: Writing = { rects: [], cells: [], looks: [] };
  for (let block = 0; block < tile.ids.length; block++) {
    const [x, y, width, height] = tile.rects.subarray(block * 4, block * 4 + 4);
    const name = nameOf(tile, block);
    const title = tile.titles[block];
    const opens = contents.get(tile.ids[block]) ?? 0;
    const isRaised = opens === 0 && signatureOf(tile, block) !== '';
    const top = title * (isRaised ? RAISED_NAME_TOP : NAME_TOP);
    const left = title * LEFT;
    write(writing, letters, name, x + left, y + top, title * NAME, width - 2 * left, opens);
    if (opens > 0) {
      const label = fitLabel(name, width * LABEL_WIDTH, height * LABEL_HEIGHT);
      const size = Math.min(label.size, height * LARGEST_LABEL);
      for (const line of placeLabel({ ...label, size }, x + width / 2, y + height / 2)) {
        write(writing, letters, line.text, line.x, line.y, size, width, -opens);
      }
    }
  }
  return writing;
}

/**
 * Writes the signatures of all blocks, as much of them as there is room for: below the name, or
 * next to it if the block has contents.
 */
export function writeSignatures(
  tile: Tile,
  contents: ReadonlyMap<number, number>,
  letters: Letters,
): Writing {
  const writing: Writing = { rects: [], cells: [], looks: [] };
  for (let block = 0; block < tile.ids.length; block++) {
    const signature = signatureOf(tile, block);
    if (signature === '') {
      continue;
    }
    const [x, y, width, height] = tile.rects.subarray(block * 4, block * 4 + 4);
    const title = tile.titles[block];
    const opens = contents.get(tile.ids[block]) ?? 0;
    const [size, left] = [title * SIGNATURE, title * LEFT];
    const room = width - 2 * left;
    if (opens === 0) {
      const top = title * SIGNATURE_TOP;
      const lines = 1 + Math.floor((height - top - size) / (size * LINE));
      linesOf(signature, room, size, lines).forEach((line, index) => {
        write(writing, letters, line, x + left, y + top + index * size * LINE, size, room, 0);
      });
    } else {
      const taken = letters.widthOf(nameOf(tile, block), title * NAME) + left;
      if (room - taken >= letters.widthOf('0'.repeat(FEWEST_LETTERS), size)) {
        // On the same line as the name. Letters stand on it at 4/5 of their size.
        const top = title * NAME_TOP + (title * NAME - size) * 0.8;
        write(writing, letters, signature, x + left + taken, y + top, size, room - taken, opens);
      }
    }
  }
  return writing;
}

function write(
  { rects, cells, looks }: Writing,
  letters: Letters,
  text: string,
  x: number,
  y: number,
  size: number,
  room: number,
  opens: number,
) {
  letters.write(text, x, y, size, room, rects, cells);
  while (looks.length < rects.length / 2) {
    looks.push(size, opens);
  }
}
