import type { Excerpt } from '../generated/Excerpt';
import type { Piece } from '../generated/Piece';
import type { Area, Camera, Size } from './camera';

/** The code of a block as one text. Positions in it count from 0. */
export interface Code {
  text: string;
  colors: { from: number; to: number; token: NonNullable<Piece['token']> }[];
  /** The number that each line has in its file. */
  numbers: number[];
  /** Where the code of each file begins. */
  files: { at: number; name: string }[];
  /** Where the code itself begins, after the comments in front of it. */
  start: number;
}

export function join(excerpts: readonly Excerpt[]): Code {
  let text = '';
  let start: number | undefined;
  const colors: Code['colors'] = [];
  const numbers: number[] = [];
  const files: Code['files'] = [];
  for (const [index, excerpt] of excerpts.entries()) {
    if (index > 0) {
      text += '\n';
    }
    if (excerpt.file !== excerpts[index - 1]?.file) {
      files.push({ at: text.length, name: excerpt.file });
    }
    let line = excerpt.line;
    numbers.push(line);
    for (const piece of excerpt.pieces) {
      const from = text.length;
      text += piece.text;
      if (piece.token) {
        colors.push({ from, to: text.length, token: piece.token });
      }
      if (piece.token !== 'comment' && piece.text.trim() !== '') {
        start ??= from + piece.text.search(/\S/);
      }
      for (const _ of piece.text.matchAll(/\n/g)) {
        numbers.push(++line);
      }
    }
  }
  return { text, colors, numbers, files, start: start ?? 0 };
}

/** The file that some of the code comes from. */
export const fileAt = ({ files }: Code, position: number): string =>
  files.findLast(({ at }) => at <= position)?.name ?? '';

/** How many columns a tab takes at most. */
export const TAB = 4;
/** Lines that are too long go on this much further to the right, but never further than that. */
const HANGING = { by: 4, most: 16 };

/** The column in which to continue a line that is too long, so that it still belongs to the first. */
export function hangingIndent(line: string): number {
  const [indentation] = line.match(/^[ \t]*/) ?? [''];
  const columns = Array.from(indentation).reduce((at, c) => (c === '\t' ? at + TAB - (at % TAB) : at + 1), 0);
  return Math.min(columns + HANGING.by, HANGING.most);
}

/**
 * Where to show the contents of an area on the screen. If the area is larger than that, the contents
 * fill the screen and stay there for as long as it does.
 */
export function placeOn(screen: Size, { x, y, zoom }: Camera, area: Area): Area {
  const within = (start: number, length: number, room: number) => {
    const visible = Math.min(length, room);
    return { start: Math.max(start, Math.min(0, start + length - visible)), length: visible };
  };
  const across = within((area.x - x) * zoom + screen.width / 2, area.width * zoom, screen.width);
  const down = within((area.y - y) * zoom + screen.height / 2, area.height * zoom, screen.height);
  return { x: across.start, y: down.start, width: across.length, height: down.length };
}
