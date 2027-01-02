// Adds the positions that ELK would choose to every scope in this folder.
//
// ELK is only a yardstick for our own layout. Nothing we ship contains it.
//
//   npm install --prefix .corpus/tools/elk --no-save elkjs@0.12.2
//   node fixtures/layout/elk.mjs .corpus/tools/elk

import { readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { resolve } from 'node:path';

const require = createRequire(resolve(process.argv[2], 'package.json'));
const ELK = require('elkjs/lib/elk.bundled.js');
const elk = new ELK();
const layoutOptions = {
  'elk.algorithm': 'layered',
  'elk.direction': 'RIGHT',
  'elk.layered.spacing.nodeNodeBetweenLayers': '64',
  'elk.spacing.nodeNode': '24',
  'elk.randomSeed': '1',
};

for (const file of readdirSync(import.meta.dirname).filter((name) => name.endsWith('.json'))) {
  const path = resolve(import.meta.dirname, file);
  const { scope, blocks, wires } = JSON.parse(readFileSync(path, 'utf8'));
  const { children } = await elk.layout({
    id: 'scope',
    layoutOptions,
    children: blocks.map(({ width, height }, i) => ({ id: `${i}`, width, height })),
    edges: wires.map(([from, to], i) => ({ id: `wire${i}`, sources: [`${from}`], targets: [`${to}`] })),
  });
  const positions = children
    .toSorted((a, b) => Number(a.id) - Number(b.id))
    .map(({ x, y }) => [Math.round(x), Math.round(y)]);
  const lines = blocks.map((block) => `    ${JSON.stringify(block)}`).join(',\n');
  writeFileSync(
    path,
    `{\n  "scope": ${JSON.stringify(scope)},\n  "blocks": [\n${lines}\n  ],\n` +
      `  "wires": ${JSON.stringify(wires)},\n  "elk": ${JSON.stringify(positions)}\n}\n`,
  );
}
