import { Channel, invoke } from '@tauri-apps/api/core';
import type { Details } from './generated/Details';
import type { Excerpt } from './generated/Excerpt';
import type { FrameReport } from './generated/FrameReport';
import type { Launch } from './generated/Launch';
import type { Listed } from './generated/Listed';
import type { Listing } from './generated/Listing';
import type { News } from './generated/News';
import type { Opened } from './generated/Opened';
import type { Position } from './generated/Position';
import type { Traced } from './generated/Traced';
import { readTiles, type Tile } from './map/tile';

/** The Rust side of the window. */
export const launch = () => invoke<Launch>('launch');

/** Lets the user pick a folder. */
export const chooseFolder = () => invoke<string | null>('choose_folder');

/** Lets language servers look at the open folder, now and later. */
export const trustFolder = () => invoke('trust_folder');

export const finishFrameCheck = (report: FrameReport) => invoke('finish_frame_check', { report });

/** Called with every new map, and with what there is to know about it. Without scopes, it is the same map. */
export type OnNews = (news: News, tiles: Tile[] | undefined) => void;

/**
 * The version of the map that the view shows. Ids mean nothing without it: in the next one, they belong
 * to other blocks.
 */
let version = 0;
/** How many folders were opened so far. */
let folders = 0;

/**
 * Reads a folder and shows its blocks. After that, news come whenever someone changes the code, or when
 * wires are found.
 */
export function openFolder(path: string, tell: OnNews): Promise<Opened> {
  const folder = ++folders;
  const tiles: Tile[] = [];
  const onNews = new Channel<ArrayBuffer | News>((message) => {
    // The work for the folder before can take a moment to end.
    if (folder !== folders) {
      return;
    }
    // First all scopes, in several messages, and then what they belong to.
    if (message instanceof ArrayBuffer) {
      tiles.push(...readTiles(message));
      return;
    }
    const isNew = message.version !== version;
    version = message.version;
    tell(message, isNew ? tiles.splice(0) : undefined);
  });
  version = 0;
  return invoke<Opened>('open_folder', { path, onNews });
}

/** Reads the open folder again and looks up everything. */
export const refresh = () => invoke('refresh');

/** Arranges the parts of the map anew that have become hard to read. */
export const tidyUp = () => invoke('tidy_up');

/** Puts everything back to where it was before that. */
export const undoTidyUp = () => invoke('undo_tidy_up');

/** The blocks whose names fit, the best ones first. */
export const findBlocks = (query: string) => invoke<Listing<Listed>>('find_blocks', { query, version });

/** What there is to know about a block. */
export const lookAt = (id: number) => invoke<Details | null>('look_at', { id, version });

/** The wires between a block and all that it has to do with, on their whole way. */
export const trace = (id: number) => invoke<Traced[]>('trace', { id, version });

/** The code of some blocks, in the same order. */
export const readCode = (ids: number[]) => invoke<Excerpt[][]>('read_code', { ids, version });

/** Opens the user's editor there: the one with this name, or the one that is best for the language. */
export const openInEditor = (position: Position, editor?: string) =>
  invoke('open_in_editor', { position, editor });
