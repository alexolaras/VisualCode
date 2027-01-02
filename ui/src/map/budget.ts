import type { Area } from './camera';
import { FINE, NONE, type Tile } from './tile';

/** This many wires on the screen are drawn at full strength. */
const BUDGET = 150;

/** The rank of wires that never are, because they only go on with one that counts elsewhere. */
export const LAST = 1e12;
/** When the budget changes, wires take about this many milliseconds to follow. */
const FADE = 100;
/** Longer pauses than this between two pictures do not count. Nothing was drawn, so nothing faded. */
export const FRAME = 32;

/**
 * The place of each wire in the order of all wires of the map, by tile. The one that stands for
 * the most references is 1.
 *
 * No two have the same, so there are never more at full strength than the budget allows.
 */
export function rankWires(tiles: readonly Tile[]): Float64Array[] {
  const ranks = tiles.map(({ wires }) => new Float64Array(wires.length / 4).fill(LAST));
  const inside = tiles.flatMap(({ wires }, tile) =>
    Array.from(ranks[tile], (_, wire) => ({ tile, wire, count: wires[wire * 4 + 2] })).filter(
      ({ wire }) => wires[wire * 4] !== NONE && wires[wire * 4 + 1] !== NONE,
    ),
  );
  // Among equals, those of outer containers come first, just as their tiles do.
  inside.sort((a, b) => b.count - a.count);
  inside.forEach(({ tile, wire }, before) => {
    ranks[tile][wire] = before + 1;
  });
  return ranks;
}

/** Whether any part of a wire is in an area of its scope. */
export function passesThrough({ wires, lines, linesBefore }: Tile, wire: number, area: Area): boolean {
  const [left, top] = [area.x * FINE, area.y * FINE];
  const [right, bottom] = [left + area.width * FINE, top + area.height * FINE];
  for (let line = wires[wire * 4 + 3]; line !== NONE; line = linesBefore[line]) {
    const at = line * 4;
    const [x, y, endX, endY] = [lines[at], lines[at + 1], lines[at + 2], lines[at + 3]];
    // Lines are level or upright, so this is exact.
    if (
      Math.min(x, endX) <= right &&
      Math.max(x, endX) >= left &&
      Math.min(y, endY) <= bottom &&
      Math.max(y, endY) >= top
    ) {
      return true;
    }
  }
  return false;
}

/**
 * The last rank that is drawn at full strength, if wires with these are on the screen. If there is
 * room for all, it is the last one on the map.
 */
export function lastInBudget(ranks: number[], lastOnMap: number): number {
  return ranks.length < BUDGET ? lastOnMap : ranks.sort((a, b) => a - b)[BUDGET - 1];
}

/**
 * The next step from one last rank to another, some milliseconds later.
 *
 * Whole containers come and go when the camera moves, and with them many wires that count. If
 * others followed at once, they would flicker.
 */
export function approach(last: number, goal: number, milliseconds: number): number {
  const share = 1 - Math.exp(-Math.min(milliseconds, FRAME) / FADE);
  // Wires fade by the ratio of their rank to the last one, so this is what has to change evenly.
  const left = Math.log((goal + 1) / (last + 1)) * (1 - share);
  return Math.abs(left) < 0.01 ? goal : (goal + 1) / Math.exp(left) - 1;
}
