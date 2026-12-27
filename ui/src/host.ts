import { Channel, invoke } from '@tauri-apps/api/core';
import type { Details } from './generated/Details';
import type { Excerpt } from './generated/Excerpt';
import type { FrameReport } from './generated/FrameReport';
import type { Launch } from './generated/Launch';
import type { Listed } from './generated/Listed';
import type { Listing } from './generated/Listing';
import type { Opened } from './generated/Opened';
import type { Position } from './generated/Position';
import type { Search } from './generated/Search';
import type { Settled } from './generated/Settled';
import type { Traced } from './generated/Traced';
import { readTiles, type Tile } from './map/tile';

/** The Rust side of the window. */
export const launch = () => invoke<Launch>('launch');

/** Lets the user pick a folder. */
export const chooseFolder = () => invoke<string | null>('choose_folder');

/** Lets language servers look at the open folder, now and later. */
export const trustFolder = () => invoke('trust_folder');

export const finishFrameCheck = (report: FrameReport) => invoke('finish_frame_check', { report });

/** Reads a folder. The scopes have only the wires that are known from the last time. */
export async function openFolder(path: string): Promise<{ opened: Opened; tiles: Tile[] }> {
  const { onTiles, arrived } = tileChannel();
  const opened = await invoke<Opened>('open_folder', { path, onTiles });
  return { opened, tiles: await arrived };
}

/**
 * Finds the wires of the open folder: all of them, or only those that may have changed. Nothing comes
 * back if another folder was opened meanwhile.
 */
export async function drawWires(
  everything: boolean,
  onSearch: (search: Search) => void,
): Promise<{ settled: Settled; tiles: Tile[] } | undefined> {
  const { onTiles, arrived } = tileChannel();
  const onProgress = new Channel<Search>(onSearch);
  const settled = await invoke<Settled | null>('draw_wires', { everything, onProgress, onTiles });
  return settled ? { settled, tiles: await arrived } : undefined;
}

/** The blocks whose names fit, the best ones first. */
export const findBlocks = (query: string) => invoke<Listing<Listed>>('find_blocks', { query });

/** What there is to know about a block. */
export const lookAt = (id: number) => invoke<Details | null>('look_at', { id });

/** The wires between a block and all that it has to do with, on their whole way. */
export const trace = (id: number) => invoke<Traced[]>('trace', { id });

/** The code of some blocks, in the same order. */
export const readCode = (ids: number[]) => invoke<Excerpt[][]>('read_code', { ids });

/** Opens the user's editor there: the one with this name, or the one that is best for the language. */
export const openInEditor = (position: Position, editor?: string) =>
  invoke('open_in_editor', { position, editor });

/** How many parts of the map have become hard to read. */
export const countUntidy = () => invoke<number>('count_untidy');

/** Arranges those parts anew. */
export const tidyUp = () => changeMap('tidy_up');

/** Puts everything back to where it was before that. */
export const undoTidyUp = () => changeMap('undo_tidy_up');

async function changeMap(command: string): Promise<Tile[]> {
  const { onTiles, arrived } = tileChannel();
  await invoke(command, { onTiles });
  return arrived;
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
