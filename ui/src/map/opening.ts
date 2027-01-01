import { FRAME } from './budget';

/**
 * A small container shows only its name, which keeps the map readable and limits what there is to
 * draw. From this size of its contents on, in pixels, it shows those instead.
 */
const OPENS = 175;
/** It stays open until they are this much smaller, so that it does not flicker. */
const STAYS = 0.85;
/** How long it takes to open or close, in milliseconds. */
const FADE = 120;

/**
 * How far a container is open, from 0 to 1, some milliseconds after it was open as far as `before`.
 *
 * It never stays in between, where people could read neither its name nor what is inside. If nobody
 * has seen it `before`, there is nothing to fade.
 */
export function openness(size: number, before: number | undefined, milliseconds: number): number {
  const isOpen = size >= (isMostlyOpen(before) ? OPENS * STAYS : OPENS);
  if (before === undefined) {
    return isOpen ? 1 : 0;
  }
  const step = Math.min(milliseconds, FRAME) / FADE;
  return isOpen ? Math.min(1, before + step) : Math.max(0, before - step);
}

/** Whether people see what is inside rather than the name. */
export const isMostlyOpen = (openness = 0) => openness >= 0.5;
