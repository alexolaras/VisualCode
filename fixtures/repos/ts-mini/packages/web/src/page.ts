declare global {
  /** Adds to the browser's own Window. Whoever mentions that does not depend on this file. */
  interface Window {
    shop?: string;
  }
}

/** Ours, although what it does comes from outside. */
const print = console.log;

export function show(page: Window) {
  print(page.document.title);
}
