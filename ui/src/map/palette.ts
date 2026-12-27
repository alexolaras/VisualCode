export type Color = readonly [number, number, number, number];

/** Colors of the map, as red, green, blue and opacity from 0 to 255. */
export const BACKGROUND = 0x10151d;

/** In the order of `BlockStyle` in plat-engine. */
const BLOCKS: readonly Color[] = [
  [38, 46, 60, 255], // anything unknown
  [22, 29, 40, 255], // package
  [27, 35, 49, 255], // folder
  [32, 43, 61, 255], // file
  [58, 48, 84, 255], // type
  [35, 66, 92, 255], // function
  [45, 49, 66, 255], // field
  [38, 72, 70, 255], // constant or variable
  [42, 52, 74, 255], // group
];

/** Wires at rest. There are many, so they stay in the background. */
export const WIRE: Color = [115, 153, 204, 90];
/** Those that lead out of their container, or come in. */
export const WIRE_OUTSIDE: Color = [115, 153, 204, 40];
/** Where they pass through the side of the container. */
export const PIN: Color = [115, 153, 204, 200];
/** Wires of the selected block: what it uses, and what uses it. */
export const WIRE_OUT: Color = [255, 176, 92, 255];
export const WIRE_IN: Color = [108, 214, 160, 255];
export const SELECTION = 0xffffff;

export function blockColor(style: number): Color {
  return BLOCKS[style] ?? BLOCKS[0];
}
