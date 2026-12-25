/** Width of a letter and height of a line, as shares of the font size. The font is monospaced. */
const LETTER = 0.6;
const LINE = 1.15;

export interface Label {
  lines: string[];
  size: number;
}

/**
 * Breaks a name into lines so that it can be written as large as possible in a box.
 *
 * Lines only end where one word of the name ends: after punctuation or a space, or before a capital
 * letter.
 */
export function fitLabel(name: string, width: number, height: number): Label {
  const words = name.split(/(?<=[/\-_. ])|(?<=[\p{Ll}\d])(?=\p{Lu})/u);
  const longest = Math.max(...words.map((word) => word.trimEnd().length));
  let best: Label = { lines: [name], size: 0 };
  for (let letters = longest; letters <= name.length; letters++) {
    const lines = wrap(words, letters);
    const size = Math.min(width / (letters * LETTER), height / (lines.length * LINE));
    if (size > best.size) {
      best = { lines, size };
    }
  }
  return best;
}

function wrap(words: readonly string[], letters: number): string[] {
  const lines: string[] = [];
  for (const word of words) {
    const last = lines.at(-1);
    if (last !== undefined && (last + word).trimEnd().length <= letters) {
      lines[lines.length - 1] = last + word;
    } else {
      lines.push(word);
    }
  }
  // A space at the end of a line would move it away from the middle.
  return lines.map((line) => line.trimEnd());
}

/** Where the lines of a label start, if its middle is at `x`, `y`. */
export function placeLabel({ lines, size }: Label, x: number, y: number) {
  const top = y - (lines.length * LINE * size) / 2;
  return lines.map((text, line) => ({
    text,
    x: x - (text.length * LETTER * size) / 2,
    y: top + line * LINE * size,
  }));
}
