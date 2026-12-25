// Asks Vue's released tools where references lead: TypeScript 6 with Vue's plugin for it.
//
//   node vue-answers.mjs <node_modules> <repository> <questions.json> <answers.json>
//
// Questions: { "src/App.vue": [[line, column], ...], ... }
// Answers: the same, with a list of [file, [line, column], [line, column]] for each position.
//
// Lines and columns count from zero. Targets outside the repository are left out.

import { spawn } from 'node:child_process';
import { readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, relative } from 'node:path';

const [packages, repository, questionsFile, answersFile] = process.argv.slice(2);
const server = spawn(
  process.execPath,
  [
    '--max-old-space-size=8192',
    join(packages, 'typescript/lib/tsserver.js'),
    ...['--globalPlugins', '@vue/typescript-plugin'],
    ...['--pluginProbeLocations', dirname(packages)],
    '--disableAutomaticTypingAcquisition',
    '--suppressDiagnosticEvents',
  ],
  { stdio: ['pipe', 'pipe', 'inherit'] },
);
server.on('exit', (code) => {
  console.error(`tsserver ended early, with code ${code}`);
  process.exit(1);
});

let sequence = 0;
const waiting = new Map();
const send = (command, args) => {
  sequence += 1;
  const request = { seq: sequence, type: 'request', command, arguments: args };
  server.stdin.write(`${JSON.stringify(request)}\n`);
  return sequence;
};
const ask = (command, args) =>
  new Promise((resolve) => waiting.set(send(command, args), resolve));

let input = Buffer.alloc(0);
server.stdout.on('data', (chunk) => {
  input = Buffer.concat([input, chunk]);
  for (;;) {
    const header = input.indexOf('\r\n\r\n');
    if (header < 0) return;
    const end = header + 4 + Number(/\d+/.exec(input.toString('ascii', 0, header))[0]);
    if (input.length < end) return;
    const message = JSON.parse(input.toString('utf8', header + 4, end));
    input = input.subarray(end);
    if (message.type === 'response') {
      waiting.get(message.request_seq)?.(message);
      waiting.delete(message.request_seq);
    }
  }
});

const position = ({ line, offset }) => [line - 1, offset - 1];
const inRepository = (path) => {
  const file = relative(repository, path).replaceAll('\\', '/');
  return /^\.\.|:|(^|\/)node_modules\//.test(file) ? undefined : file;
};

// Scripts inside of components are neither plain TypeScript nor something unknown.
const vue = { extension: 'vue', isMixedContent: false, scriptKind: 7 };
await ask('configure', { extraFileExtensions: [vue] });
const answers = {};
for (const [name, positions] of Object.entries(JSON.parse(readFileSync(questionsFile, 'utf8')))) {
  const file = join(repository, name).replaceAll('\\', '/');
  send('open', { file, projectRootPath: repository });
  const replies = await Promise.all(
    positions.map(([line, column]) =>
      ask('definition', { file, line: line + 1, offset: column + 1 }),
    ),
  );
  send('close', { file });
  answers[name] = replies.map(({ success, message, body }) => {
    if (!success) throw new Error(`${name}: ${message}`);
    return body.flatMap(({ file, start, end }) => {
      const target = inRepository(file);
      return target === undefined ? [] : [[target, position(start), position(end)]];
    });
  });
}
writeFileSync(answersFile, JSON.stringify(answers));
process.exit(0);
