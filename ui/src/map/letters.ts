import TinySDF from '@mapbox/tiny-sdf';
import { BufferImageSource } from 'pixi.js';

/** A letter in the atlas. Lengths are in pixels at the size the atlas is drawn in. */
interface Letter {
  /** Where it is in the atlas, from 0 to 1. */
  cell: readonly [number, number, number, number];
  width: number;
  height: number;
  /** From the pen position to the left edge, and from the baseline up to the top edge. */
  left: number;
  top: number;
  advance: number;
}

const SIZE = 40;
const BUFFER = 5;
const ATLAS = 1024;

/**
 * A texture with all letters used so far.
 *
 * It stores distances to the outline instead of pixels, so one small picture
 * per letter stays sharp at every zoom.
 */
export class Letters {
  readonly atlas = new BufferImageSource({
    resource: new Uint8Array(ATLAS * ATLAS),
    width: ATLAS,
    height: ATLAS,
    format: 'r8unorm',
    alphaMode: 'no-premultiply-alpha',
    scaleMode: 'linear',
  });

  #painter = new TinySDF({
    fontSize: SIZE,
    buffer: BUFFER,
    radius: 10,
    cutoff: 0.25,
    fontFamily: 'ui-monospace, "Cascadia Mono", Consolas, Menlo, monospace',
  });
  #known = new Map<string, Letter>();
  #x = 0;
  #y = 0;
  #rowHeight = 0;

  /** How much room a line of text takes. */
  widthOf(text: string, size: number): number {
    return Array.from(text).reduce(
      (width, character) => width + (this.#letter(character).advance * size) / SIZE,
      0,
    );
  }

  /**
   * Adds the rectangles of a line of text to `rects` and `cells`, starting at
   * the top left corner `x`, `y`. Shortens the text if it is wider than `room`.
   */
  write(text: string, x: number, y: number, size: number, room: number, rects: number[], cells: number[]) {
    const scale = size / SIZE;
    const letters = Array.from(text, (character) => this.#letter(character));
    const ellipsis = this.#letter('…');
    const widthOf = (list: Letter[]) => list.reduce((sum, letter) => sum + letter.advance * scale, 0);
    if (widthOf(letters) > room) {
      while (letters.length > 0 && widthOf(letters) + ellipsis.advance * scale > room) {
        letters.pop();
      }
      letters.push(ellipsis);
    }
    const baseline = y + size * 0.8;
    let pen = x;
    for (const letter of letters) {
      if (letter.width > 0) {
        rects.push(
          pen + (letter.left - BUFFER) * scale,
          baseline - (letter.top + BUFFER) * scale,
          letter.width * scale,
          letter.height * scale,
        );
        cells.push(...letter.cell);
      }
      pen += letter.advance * scale;
    }
  }

  #letter(character: string): Letter {
    let letter = this.#known.get(character);
    if (!letter) {
      letter = this.#paint(character);
      this.#known.set(character, letter);
    }
    return letter;
  }

  #paint(character: string): Letter {
    const { data, width, height, glyphTop, glyphLeft, glyphAdvance } = this.#painter.draw(character);
    const blank = {
      cell: [0, 0, 0, 0],
      width: 0,
      height: 0,
      left: 0,
      top: 0,
      advance: glyphAdvance,
    } as const;
    if (character.trim() === '') {
      return blank;
    }
    if (this.#x + width > ATLAS) {
      this.#x = 0;
      this.#y += this.#rowHeight;
      this.#rowHeight = 0;
    }
    if (this.#y + height > ATLAS) {
      // Full after some 400 different letters. Rare ones then show as gaps.
      return blank;
    }
    const pixels = this.atlas.resource as Uint8Array;
    for (let row = 0; row < height; row++) {
      const line = data.subarray(row * width, (row + 1) * width);
      pixels.set(line, (this.#y + row) * ATLAS + this.#x);
    }
    this.atlas.update();
    const cell = [this.#x / ATLAS, this.#y / ATLAS, width / ATLAS, height / ATLAS] as const;
    this.#x += width;
    this.#rowHeight = Math.max(this.#rowHeight, height);
    return { cell, width, height, left: glyphLeft, top: glyphTop, advance: glyphAdvance };
  }
}
