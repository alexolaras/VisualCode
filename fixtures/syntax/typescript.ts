import fs, { readFile as read, type Stats } from "node:fs";
import * as path from "node:path";
export { helper as renamed } from "./helper";
export * from "./all";

/** Options for the loader. */
export interface LoaderOptions extends Base, ns.Other<string> {
  root: string;
  "quoted-name"?: number;
  onLoad(file: string): void;
  readonly nested: { inner: boolean };
}

export type Result<T> = { ok: true; value: T } | { ok: false; error: Error };
type Shape = { kind: "square"; size: number };

export enum Mode {
  Fast,
  Safe = "safe",
}

declare function ambient(x: number): string;
declare module "virtual:env" {
  export const env: string;
}
namespace Util {
  export function deep() {}
}

function overload(a: string): void;
function overload(a: number): void;
function overload(a: unknown) {
  function local() {}
  local();
}

export abstract class Loader<T extends Shape> extends EventEmitter implements Disposable, ns.Closer<T> {
  static #count = 0;
  private cache: Map<string, T> = new Map();
  handler = (event: Event) => this.emit(event.type);

  constructor(private readonly options: LoaderOptions) {
    super();
    this.options.root = path.join(options.root, "src");
    Loader.#count++;
  }

  @memoize
  @log("load")
  async load(file: string): Promise<T> {
    const local = () => read(file);
    return parse<T>(await local())!;
  }

  abstract size(): number;
  get [Symbol.toStringTag]() {
    return "Loader";
  }
  #secret() {}
}

export const createLoader = (options: LoaderOptions) => new Concrete(options);
export const actionSave = register({
  name: "save",
  perform: (state) => {
    const inner = { nested: () => 1 };
    return inner.nested();
  },
  keyTest: function (event) {
    return event.key === "s";
  },
});
const { a, b } = createPair(),
  c = 1;
let counter = 0;
export default class {}

// Files as a whole.
import "./polyfill";
import legacy = require("./legacy");
export * as shapes from "./shapes";
export const lazy = () => import("./lazy");

// Reads, writes, and functions that are passed on.
let limits = { fast: 1, ...defaults };
const { fast, safe: slow = 2 } = limits;
function drain(queue: Shape["size"][], { deep, inner: near }: LoaderOptions["nested"]) {
  counter += limits?.fast! + queue.length;
  queue.forEach(overload);
  setTimeout(helper, slow);
  const options: typeof limits.fast | Mode.Fast = near ? Mode.Safe : fast;
  return createLoader({ root: "", deep, options, counter });
}
export { drain, limits as bounds };
export default drain;
