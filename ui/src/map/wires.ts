import type { Traced } from '../generated/Traced';
import { type Color, WIRE, WIRE_IN, WIRE_OUT } from './palette';
import { FINE, NONE, type Tile } from './tile';

/** Straight strokes with a width, a color and a rank, one after the other. */
export interface Strokes {
  /** x and y of the start and the end of each. */
  segments: number[];
  widths: number[];
  /** Red, green, blue and opacity of each. */
  colors: number[];
  /** The best rank of all wires that each is a part of. Those with a low one may be faint. */
  ranks: number[];
}

/** At full strength no matter what else is on the screen, or as soon as any wire is. */
const ALWAYS = 0;
const FIRST = 1;

/** The position of a wire in its tile, and how many of its references to draw. */
type Part = readonly [wire: number, count: number];

/** How much wider than its wire a dot is. */
const DOT = 3;
/** The same for a pin, where wires pass through the side of a container. */
const PIN_DOT = 7;

/**
 * What to draw for all wires of a scope.
 *
 * Wires that share a line are one stroke, which is wider the more references it stands for. A dot
 * marks where they part. Without a dot, wires only cross. `ranks` has one for each wire.
 */
export function allStrokes(tile: Tile, ranks: ArrayLike<number>): Strokes {
  const strokes: Strokes = { segments: [], widths: [], colors: [], ranks: [] };
  const inside: Part[] = [];
  const through: Part[] = [];
  for (let wire = 0; wire < tile.wires.length / 4; wire++) {
    const [from, to, count] = tile.wires.subarray(wire * 4);
    (from === NONE || to === NONE ? through : inside).push([wire, count]);
  }
  // Pins stay visible, because their wires are hardly.
  addStrokes(strokes, tile, through, WIRE, (wire) => ranks[wire], FIRST);
  addStrokes(strokes, tile, inside, WIRE, (wire) => ranks[wire]);
  return strokes;
}

/** What to draw for the references of one block, in stronger colors. */
export function tracedStrokes(tile: Tile, traced: readonly Traced[]): Strokes {
  const strokes: Strokes = { segments: [], widths: [], colors: [], ranks: [] };
  const parts = (wanted: boolean) =>
    traced.filter(({ isIn }) => isIn === wanted).map(({ wire, count }): Part => [wire, count]);
  addStrokes(strokes, tile, parts(true), WIRE_IN, () => ALWAYS);
  addStrokes(strokes, tile, parts(false), WIRE_OUT, () => ALWAYS);
  return strokes;
}

function addStrokes(
  out: Strokes,
  tile: Tile,
  parts: readonly Part[],
  color: Color,
  rankOf: (wire: number) => number,
  pinRank = ALWAYS,
) {
  const { wires, linesBefore } = tile;
  // How many references end at each line, and then how many run through it.
  const counts = new Float64Array(linesBefore.length);
  // The best rank of these, and the best on any other way that they go on.
  const best = new Float64Array(counts.length).fill(Infinity);
  const second = new Float64Array(counts.length).fill(Infinity);
  const compete = (line: number, rank: number) => {
    second[line] = Math.min(second[line], Math.max(best[line], rank));
    best[line] = Math.min(best[line], rank);
  };
  for (const [wire, count] of parts) {
    const last = wires[wire * 4 + 3];
    counts[last] += count;
    compete(last, rankOf(wire));
  }
  const branches = new Uint32Array(counts.length);
  // Lines come after those that they continue, so this visits each one after all of its branches.
  for (let line = counts.length - 1; line >= 0; line--) {
    const before = linesBefore[line];
    if (counts[line] > 0 && before !== NONE) {
      counts[before] += counts[line];
      branches[before]++;
      compete(before, best[line]);
    }
  }
  const add = (segment: readonly number[], width: number, rank: number) => {
    out.segments.push(...segment);
    out.widths.push(width);
    out.colors.push(...color);
    out.ranks.push(rank);
  };
  const widthOf = (count: number) => 1 + Math.log2(count) / 2;
  counts.forEach((count, line) => {
    if (count > 0) {
      const ends = endsOf(tile, line);
      add(ends, widthOf(count), best[line]);
      if (branches[line] > 1) {
        const [x, y] = ends.slice(2);
        // A strong dot where only one strong wire goes on would look like a mistake.
        add([x, y, x, y], widthOf(count) + DOT, second[line]);
      }
    }
  });
  for (const end of [0, 1]) {
    const through = parts.filter(([wire]) => wires[wire * 4 + end] === NONE);
    if (through.length > 0) {
      const [x, y] = pinOf(tile, through[0][0], end === 0);
      const count = through.reduce((sum, [, count]) => sum + count, 0);
      add([x, y, x, y], widthOf(count) + PIN_DOT, pinRank);
    }
  }
}

function endsOf({ lines }: Tile, line: number): number[] {
  return Array.from(lines.subarray(line * 4, line * 4 + 4), (end) => end / FINE);
}

/** Where a wire passes through the side of the container: the left one if it comes in. */
function pinOf(tile: Tile, wire: number, comesIn: boolean): readonly number[] {
  const last = tile.wires[wire * 4 + 3];
  let first = last;
  while (tile.linesBefore[first] !== NONE) {
    first = tile.linesBefore[first];
  }
  // Wires begin at whichever end they share with others. All blocks are between the two pins.
  const [a, b] = [endsOf(tile, first).slice(0, 2), endsOf(tile, last).slice(2)];
  return a[0] < b[0] === comesIn ? a : b;
}
