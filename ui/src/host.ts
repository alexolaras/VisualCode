import { Channel, invoke } from '@tauri-apps/api/core';
import type { FrameReport } from './generated/FrameReport';
import type { Launch } from './generated/Launch';
import type { Opened } from './generated/Opened';
import type { Search } from './generated/Search';
import type { Settled } from './generated/Settled';
import { readTiles, type Tile } from './map/tile';

/** The Rust side of the window. */
export const launch = () => invoke<Launch>('launch');

/** Lets the user pick a folder. */
export const chooseFolder = () => invoke<string | null>('choose_folder');

/** Lets language servers look at the open folder, now and later. */
export const trustFolder = () => invoke('trust_folder');

export const finishFrameCheck = (report: FrameReport) => invoke('finish_frame_check', { report });

/** Reads a folder. The scopes have no wires yet. */
export async function openFolder(path: string): Promise<{ opened: Opened; tiles: Tile[] }> {
  const { onTiles, arrived } = tileChannel();
  const opened = await invoke<Opened>('open_folder', { path, onTiles });
  return { opened, tiles: await arrived };
}

/** Finds the wires of the open folder. Nothing comes back if another one was opened meanwhile. */
export async function drawWires(
  onSearch: (search: Search) => void,
): Promise<{ settled: Settled; tiles: Tile[] } | undefined> {
  const { onTiles, arrived } = tileChannel();
  const onProgress = new Channel<Search>(onSearch);
  const settled = await invoke<Settled | null>('draw_wires', { onProgress, onTiles });
  return settled ? { settled, tiles: await arrived } : undefined;
}

/** Collects the scopes of a scene, which come in several messages and end with an empty one. */
function tileChannel() {
  const tiles: Tile[] = [];
  const onTiles = new Channel<ArrayBuffer>();
  const arrived = new Promise<Tile[]>((resolve, reject) => {
    onTiles.onmessage = (message) => {
      if (message.byteLength === 0) {
        resolve(tiles);
        return;
      }
      try {
        tiles.push(...readTiles(message));
      } catch (error) {
        reject(error);
      }
    };
  });
  return { onTiles, arrived };
}
