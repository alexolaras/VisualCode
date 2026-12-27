import { type Color, WIRE, WIRE_IN, WIRE_OUT } from './palette';
import { FINE, NONE, type Tile } from './tile';

/** Straight strokes with a width and a color, one after the other. */
export interface Strokes {
  /** x and y of the start and the end of each. */
  segments: number[];
  widths: number[];
  /** Red, green, blue and opacity of each. */
  colors: number[];
}

/** How much wider than its wire a dot is. */
const DOT = 3;

/**
 * What to draw for the wires of a scope: all of them, or only those of one block, in stronger colors.
 *
 * Wires that share a line are one stroke, which is wider the more references it stands for. A dot
 * marks where they part. Without a dot, wires only cross.
 */
export function strokes(tile: Tile, only?: number): Strokes {
  const { wires } = tile;
  const strokes: Strokes = { segments: [], widths: [], colors: [] };
  const draw = (color: Color, belongs: (from: number, to: number) => boolean) => {
    const counts = new Float64Array(tile.linesBefore.length);
    for (let wire = 0; wire < wires.length; wire += 4) {
      const [from, to, count, line] = wires.subarray(wire, wire + 4);
      if (belongs(from, to)) {
        counts[line] += count;
      }
    }
    trace(tile, counts, color, strokes);
  };
  if (only === undefined) {
    draw(WIRE, () => true);
  } else {
    draw(WIRE_IN, (_, to) => to === only);
    draw(WIRE_OUT, (from) => from === only);
  }
  return strokes;
}

/** Follows wires back from their last lines. `counts` has how many references end at each line. */
function trace({ lines, linesBefore }: Tile, counts: Float64Array, color: Color, out: Strokes) {
  const branches = new Uint32Array(counts.length);
  // Lines come after those that they continue, so this visits each one after all of its branches.
  for (let line = counts.length - 1; line >= 0; line--) {
    const before = linesBefore[line];
    if (counts[line] > 0 && before !== NONE) {
      counts[before] += counts[line];
      branches[before]++;
    }
  }
  const add = (segment: number[], width: number) => {
    out.segments.push(...segment);
    out.widths.push(width);
    out.colors.push(...color);
  };
  counts.forEach((count, line) => {
    if (count > 0) {
      const ends = Array.from(lines.subarray(line * 4, line * 4 + 4), (end) => end / FINE);
      const width = 1 + Math.log2(count) / 2;
      add(ends, width);
      if (branches[line] > 1) {
        const [x, y] = ends.slice(2);
        add([x, y, x, y], width + DOT);
      }
    }
  });
}
