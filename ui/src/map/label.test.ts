import { expect, test } from 'vitest';
import { fitLabel, linesOf, placeLabel } from './label';

test('breaks names between words, and only if that makes them larger', () => {
  expect(fitLabel('fractional-indexing', 100, 100).lines).toEqual(['fractional-', 'indexing']);
  expect(fitLabel('packages/math', 100, 60).lines).toEqual(['packages/', 'math']);
  expect(fitLabel('getElementBounds', 60, 100).lines).toEqual(['get', 'Element', 'Bounds']);
  expect(fitLabel('App.tsx', 400, 40).lines).toEqual(['App.tsx']);
  expect(fitLabel('get… methods', 100, 100).lines).toEqual(['get…', 'methods']);
  expect(fitLabel('A–F fields and properties', 100, 60).lines).toEqual(['A–F fields', 'and', 'properties']);
  expect(fitLabel('', 100, 100).lines).toEqual(['']);
});

test('stays inside its box', () => {
  for (const [name, width, height] of [
    ['@excalidraw/excalidraw', 300, 40],
    ['aVeryLongNameInACorner', 30, 30],
    ['x', 500, 20],
  ] as const) {
    const label = fitLabel(name, width, height);
    const places = placeLabel(label, 0, 0);
    expect(label.lines.join('')).toBe(name);
    for (const { text, x, y } of places) {
      expect(-x * 2).toBeLessThanOrEqual(width + 0.001);
      expect(x + text.length * 0.6 * label.size).toBeCloseTo(-x);
      expect(y).toBeGreaterThanOrEqual(-height / 2 - 0.001);
    }
  }
});

test('breaks longer text between words, and words only if they fit on no line', () => {
  // Ten letters per line.
  const lines = (text: string, most = 9) => linesOf(text, 63, 10, most);
  expect(lines('(id: string): User')).toEqual(['(id:', 'string):', 'User']);
  expect(lines(': ExcalidrawElement')).toEqual([': Excalidr', 'awElement']);
  expect(lines('(a, b) => void')).toEqual(['(a, b) =>', 'void']);
  expect(lines('()')).toEqual(['()']);
  // The rest is for whoever writes the line to cut off.
  expect(lines('one two three four five six', 2)).toEqual(['one two', 'three four five six']);
});
