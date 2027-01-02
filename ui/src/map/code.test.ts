import { describe, expect, it } from 'vitest';
import type { Excerpt } from '../generated/Excerpt';
import { fileAt, hangingIndent, join, placeOn } from './code';

const excerpt = (
  file: string,
  line: number,
  ...pieces: [Excerpt['pieces'][0]['token'], string][]
): Excerpt => ({
  file,
  line,
  pieces: pieces.map(([token, text]) => ({ token, text })),
});

describe('join', () => {
  it('knows the color, the number and the file of everything', () => {
    const code = join([
      excerpt(
        'a.cs',
        7,
        ['comment', '/// One.\n'],
        ['keyword', 'class'],
        [null, ' '],
        ['type', 'A'],
        [null, ';'],
      ),
      excerpt('b.cs', 3, ['keyword', 'class'], [null, ' {\n\n}']),
    ]);
    expect(code.text).toBe('/// One.\nclass A;\nclass {\n\n}');
    const colored = code.colors.map(({ from, to, token }) => [token, code.text.slice(from, to)]);
    expect(colored).toEqual([
      ['comment', '/// One.\n'],
      ['keyword', 'class'],
      ['type', 'A'],
      ['keyword', 'class'],
    ]);
    expect(code.numbers).toEqual([7, 8, 3, 4, 5]);
    expect(code.files).toEqual([
      { at: 0, name: 'a.cs' },
      { at: 18, name: 'b.cs' },
    ]);
    expect([0, 17, 18, 27].map((at) => fileAt(code, at))).toEqual(['a.cs', 'a.cs', 'b.cs', 'b.cs']);
    expect(code.start).toBe(9);
  });

  it('names each file once', () => {
    const code = join([excerpt('a.ts', 1, [null, 'f();']), excerpt('a.ts', 2, [null, 'g();'])]);
    const files = [{ at: 0, name: 'a.ts' }];
    expect(code).toEqual({ text: 'f();\ng();', colors: [], numbers: [1, 2], files, start: 0 });
  });

  it('finds where the code begins', () => {
    const start = (...pieces: Parameters<typeof excerpt>[2][]) => join([excerpt('a.ts', 1, ...pieces)]).start;
    expect(
      start(['comment', '// a\n'], [null, '\n'], ['comment', '// b\n'], [null, '\n  b'], ['comment', '// c']),
    ).toBe(14);
    expect(start(['comment', '// a'])).toBe(0);
  });
});

describe('hangingIndent', () => {
  it('goes on to the right of where the line begins', () => {
    expect(['a', '  a', '\ta', ' \t a', '', ' '.repeat(40)].map(hangingIndent)).toEqual([4, 6, 8, 9, 4, 16]);
  });
});

describe('placeOn', () => {
  const screen = { width: 100, height: 80 };

  it('follows the camera', () => {
    const area = { x: 10, y: 20, width: 30, height: 5 };
    expect(placeOn(screen, { x: 10, y: 20, zoom: 2 }, area)).toEqual({ x: 50, y: 40, width: 60, height: 10 });
    // Partly outside, it keeps its size.
    expect(placeOn(screen, { x: 40, y: 20, zoom: 2 }, area)).toEqual({
      x: -10,
      y: 40,
      width: 60,
      height: 10,
    });
  });

  it('fills the screen for as long as the area does', () => {
    const area = { x: 0, y: 0, width: 300, height: 10 };
    const at = (x: number) => placeOn(screen, { x, y: 5, zoom: 1 }, area);
    expect(at(0)).toEqual({ x: 50, y: 35, width: 100, height: 10 });
    expect(at(50).x).toBe(0);
    expect(at(250).x).toBe(0);
    expect(at(260).x).toBe(-10);
  });
});
