import { beforeEach, expect, test, vi } from 'vitest';
import type { News } from './generated/News';
import type { Tile } from './map/tile';

type Message = ArrayBuffer | News;

/** What the Rust side was asked, and how it can answer. */
const host = vi.hoisted(() => ({
  calls: [] as { command: string; args: Record<string, unknown> }[],
  channels: [] as ((message: unknown) => void)[],
}));

vi.mock('@tauri-apps/api/core', () => ({
  Channel: class {
    constructor(onMessage: (message: unknown) => void) {
      host.channels.push(onMessage);
    }
  },
  invoke: async (command: string, args: Record<string, unknown>) => {
    host.calls.push({ command, args });
  },
}));
vi.mock('./map/tile', () => ({ readTiles: (message: ArrayBuffer) => [{ id: message.byteLength }] }));

const { lookAt, openFolder } = await import('./host');

beforeEach(() => {
  host.calls.length = 0;
  host.channels.length = 0;
});

const news = (version: number, files = 1) => ({ version, files }) as News;

/** Opens a folder, and notes down what it tells: the version, and the ids of the scopes that are new. */
function open(path: string) {
  const told: [number, number[] | undefined][] = [];
  openFolder(path, ({ version }, tiles?: Tile[]) => told.push([version, tiles?.map(({ id }) => id)]));
  const send = (...messages: Message[]) =>
    messages.forEach((message) => void host.channels.at(-1)?.(message));
  return { told, send };
}

test('a map is complete once there are news about it', () => {
  const { told, send } = open('shop');
  send(new ArrayBuffer(1), new ArrayBuffer(2));
  expect(told).toEqual([]);
  send(news(1), news(1), new ArrayBuffer(3), news(2));
  expect(told).toEqual([
    [1, [1, 2]],
    [1, undefined],
    [2, [3]],
  ]);
});

test('questions are about the map that is shown', () => {
  const { send } = open('shop');
  send(news(4));
  lookAt(7);
  expect(host.calls.at(-1)).toEqual({ command: 'look_at', args: { id: 7, version: 4 } });
});

test('a folder that was closed has nothing to tell any more', () => {
  const shop = open('shop');
  const late = host.channels[0];
  const other = open('other');
  late(new ArrayBuffer(1));
  late(news(1));
  other.send(new ArrayBuffer(2), news(1));
  expect(shop.told).toEqual([]);
  expect(other.told).toEqual([[1, [2]]]);
});
