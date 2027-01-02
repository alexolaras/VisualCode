import { expect, test } from 'vitest';
import type { Letters } from './letters';
import type { Tile } from './tile';
import { largestSignature, writeNames, writeSignatures } from './writing';

/** Remembers whole lines instead of drawing their letters. */
class Lines {
  readonly written: { text: string; x: number; y: number; size: number }[] = [];
  widthOf = (text: string, size: number) => text.length * 0.6 * size;
  write(text: string, x: number, y: number, size: number, room: number, rects: number[]) {
    const fits = Math.floor(room / (0.6 * size) + 1e-6);
    this.written.push({ text: text.length > fits ? `${text.slice(0, fits - 1)}…` : text, x, y, size });
    rects.push(x, y, 0, 0);
  }
}

function tileOf(...blocks: [name: string, signature: string, width: number, height: number][]): Tile {
  const encoder = new TextEncoder();
  const texts = [...blocks.map(([name]) => name), ...blocks.map(([, signature]) => signature)];
  let end = 0;
  const ends = texts.map((text) => {
    end += encoder.encode(text).length;
    return end;
  });
  return {
    ids: Uint32Array.from(blocks, (_, block) => block + 1),
    rects: Int32Array.from(blocks.flatMap(([, , width, height]) => [0, 0, width, height])),
    titles: Int32Array.from(blocks, () => 32),
    nameEnds: Uint32Array.from(ends.slice(0, blocks.length)),
    signatureEnds: Uint32Array.from(ends.slice(blocks.length)),
    text: encoder.encode(texts.join('')),
  } as Tile;
}

function written(write: typeof writeNames, tile: Tile, containers = new Set<number>()) {
  const lines = new Lines();
  const { rects, sizes } = write(tile, containers, lines as unknown as Letters);
  expect(sizes.length).toBe(rects.length / 4);
  return lines.written;
}

test('even the lowest block has room for a signature, below its name', () => {
  const tile = tileOf(['size', ': number', 120, 32], ['mouse', '', 120, 32]);
  const [size, mouse] = written(writeNames, tile);
  const [signature, ...others] = written(writeSignatures, tile);
  expect(others).toEqual([]);
  expect(signature.text).toBe(': number');
  expect(signature.y).toBeGreaterThanOrEqual(size.y + size.size);
  expect(signature.y + signature.size).toBeLessThanOrEqual(32);
  // Only then does the name move up.
  expect([size.y, mouse.y]).toEqual([5, 9]);
});

test('a signature uses the lines there are, and the last one is cut off', () => {
  const signature = '(first: string, second: Map<string, number>, third: boolean): Promise<void>';
  for (const height of [32, 48, 64, 80, 96, 128]) {
    const lines = written(writeSignatures, tileOf(['load', signature, 120, height]));
    const last = lines[lines.length - 1];
    expect(last.y + last.size).toBeLessThanOrEqual(height);
    // Either there is no room for another line, or nothing is missing.
    const isWhole =
      lines
        .map(({ text }) => text)
        .join('')
        .replaceAll(' ', '') === signature.replaceAll(' ', '');
    expect(isWhole || last.y + last.size * 2.2 > height).toBe(true);
    expect(isWhole).toBe(!last.text.endsWith('…'));
  }
});

test('a block with contents has its signature next to its name, if there is room', () => {
  const containers = new Set([1, 2]);
  const tile = tileOf(['Order', 'extends Entity', 240, 200], ['OrderRepository', 'extends Entity', 180, 200]);
  const [name] = written(writeNames, tile, containers);
  const signatures = written(writeSignatures, tile, containers);
  expect(signatures.map(({ text }) => text)).toEqual(['extends Entity']);
  expect(signatures[0].x).toBeGreaterThan(name.x + 5 * 0.6 * name.size);
  // Letters of both stand on the same line.
  expect(signatures[0].y + signatures[0].size * 0.8).toBeCloseTo(name.y + name.size * 0.8);
});

test('a container has a large name while it is closed, and a small one while it is open', () => {
  const tile = tileOf(['Order', 'extends Entity', 240, 200], ['size', ': number', 120, 32]);
  const partsOf = (write: typeof writeNames) => {
    const lines = new Lines();
    const { parts } = write(tile, new Set([1]), lines as unknown as Letters);
    return parts.map(({ id, from, to, whenOpen }) => {
      const texts = lines.written.slice(from, to).map(({ text, size }) => `${text} ${Math.round(size)}`);
      return { id, whenOpen, texts };
    });
  };
  // The other block has no contents, so nothing about it ever changes.
  expect(partsOf(writeNames)).toEqual([
    { id: 1, whenOpen: true, texts: ['Order 16'] },
    { id: 1, whenOpen: false, texts: ['Order 48'] },
  ]);
  expect(partsOf(writeSignatures)).toEqual([{ id: 1, whenOpen: true, texts: ['extends Entity 9'] }]);
});

test('a scope without signatures never has any to read', () => {
  expect(largestSignature(tileOf(['a', '', 120, 32], ['b', '', 120, 32]))).toBe(0);
  expect(largestSignature(tileOf(['a', '', 120, 32], ['b', '()', 120, 32]))).toBe(9);
});
