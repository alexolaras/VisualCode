import {
  Buffer,
  BufferUsage,
  Container,
  Geometry,
  Mesh,
  Shader,
  UniformGroup,
  type VertexFormat,
} from 'pixi.js';
import type { Traced } from '../generated/Traced';
import { LAST, passesThrough } from './budget';
import type { Area, Camera, Size } from './camera';
import { fitLabel, placeLabel } from './label';
import type { Letters } from './letters';
import { blockColor } from './palette';
import {
  BLOCK_FRAGMENT,
  BLOCK_VERTEX,
  CONTENTS_FADE,
  LETTER_FRAGMENT,
  LETTER_VERTEX,
  SMALLEST_LETTERS,
  WIRE_FRAGMENT,
  WIRE_VERTEX,
} from './shaders';
import { nameOf, type Tile } from './tile';
import { allStrokes, type Strokes, tracedStrokes } from './wires';

/** Height of a name and the space before it, as shares of the title of its block. */
const NAME_HEIGHT = 1 / 2;
const NAME_LEFT = 5 / 16;
const NAME_TOP = 9 / 32;

/** As long as a container is closed, its name fills this much of its width and height. */
const LABEL_WIDTH = 0.84;
const LABEL_HEIGHT = 0.6;
/** But it is never larger than this, as a share of the height. */
const LARGEST_LABEL = 0.24;

/**
 * Wires of a scope this many times larger than the screen begin to fade. Most of them only pass
 * through, between blocks that are somewhere else.
 */
const WIRES_FADE_FROM = 2;
const FAINTEST_WIRES = 0.2;

/** What all scopes have in common. */
export class Materials {
  readonly corners = new Buffer({
    data: new Float32Array([0, 0, 1, 0, 1, 1, 0, 1]),
    usage: BufferUsage.VERTEX | BufferUsage.COPY_DST,
  });
  readonly triangles = new Buffer({
    data: new Uint32Array([0, 1, 2, 0, 2, 3]),
    usage: BufferUsage.INDEX | BufferUsage.COPY_DST,
  });
  readonly blocks = Shader.from({ gl: { vertex: BLOCK_VERTEX, fragment: BLOCK_FRAGMENT, name: 'blocks' } });
  readonly #budget = new UniformGroup({ uLastRank: { value: 0, type: 'f32' } });
  readonly wires = Shader.from({
    gl: { vertex: WIRE_VERTEX, fragment: WIRE_FRAGMENT, name: 'wires' },
    resources: { budget: this.#budget },
  });
  readonly names: Shader;

  constructor(readonly letters: Letters) {
    this.names = Shader.from({
      gl: { vertex: LETTER_VERTEX, fragment: LETTER_FRAGMENT, name: 'names' },
      resources: { uAtlas: letters.atlas, uSampler: letters.atlas.style },
    });
  }

  /** Wires with a rank after this one stay in the background. */
  set lastRank(rank: number) {
    this.#budget.uniforms.uLastRank = rank;
  }
}

/**
 * Draws one scope: its blocks, wires and names each take a single draw call.
 *
 * Nothing is built before the scope is on the screen for the first time. Most never are.
 */
export class ScopeView {
  /** The scopes inside its blocks. */
  readonly inside: ScopeView[] = [];
  /** How many scopes are around it. */
  readonly depth: number;
  /** Place and scale in root coordinates, in double precision. */
  readonly x: number;
  readonly y: number;
  readonly scale: number;
  readonly #materials: Materials;
  readonly #largestName: number;
  #container: Container | undefined;
  #wires: Mesh<Geometry, Shader> | undefined;
  #traced: readonly Traced[] = [];
  /** The same as something to look at. */
  #highlighted: Mesh<Geometry, Shader> | undefined;
  #names: Mesh<Geometry, Shader> | undefined;

  constructor(
    readonly tile: Tile,
    /** The rank of each wire. */
    readonly ranks: ArrayLike<number>,
    around: ScopeView | undefined,
    materials: Materials,
  ) {
    const outer = around ?? { x: 0, y: 0, scale: 1, depth: -1 };
    this.x = outer.x + tile.x * outer.scale;
    this.y = outer.y + tile.y * outer.scale;
    this.scale = tile.scale * outer.scale;
    this.depth = outer.depth + 1;
    this.#materials = materials;
    // A block without contents has only its title. Any label is smaller than this.
    this.#largestName = tile.titles.reduce(
      (largest, title, block) =>
        Math.max(largest, title * NAME_HEIGHT, tile.rects[block * 4 + 3] * LARGEST_LABEL),
      0,
    );
    around?.inside.push(this);
  }

  /** How much of the scope there is to see, from 0 to 1. */
  visibility(camera: Camera, screen: Size): number {
    const scale = this.scale * camera.zoom;
    const x = (this.x - camera.x) * camera.zoom + screen.width / 2;
    const y = (this.y - camera.y) * camera.zoom + screen.height / 2;
    const { width, height } = this.tile;
    if (x >= screen.width || y >= screen.height || x + width * scale <= 0 || y + height * scale <= 0) {
      return 0;
    }
    if (this.depth === 0) {
      return 1;
    }
    const size = this.size * camera.zoom;
    return Math.min(1, Math.max(0, (size - CONTENTS_FADE.from) / (CONTENTS_FADE.to - CONTENTS_FADE.from)));
  }

  /** The side of a square with the same area, in root coordinates. */
  get size(): number {
    return Math.sqrt(this.tile.width * this.tile.height) * this.scale;
  }

  /** The position of the block at a point in root coordinates. */
  blockAt(x: number, y: number): number | undefined {
    const [left, top] = [(x - this.x) / this.scale, (y - this.y) / this.scale];
    const { rects, ids } = this.tile;
    const found = ids.findIndex((_, block) => {
      const [x, y, width, height] = rects.subarray(block * 4, block * 4 + 4);
      return left >= x && top >= y && left < x + width && top < y + height;
    });
    return found < 0 ? undefined : found;
  }

  /** The place of a block in root coordinates. */
  areaOf(block: number): Area {
    const [x, y, width, height] = this.tile.rects.subarray(block * 4, block * 4 + 4);
    const { scale } = this;
    return { x: this.x + x * scale, y: this.y + y * scale, width: width * scale, height: height * scale };
  }

  /** The ranks of its wires that are on the screen, without those that never have full strength. */
  ranksInView(camera: Camera, screen: Size): number[] {
    const scale = this.scale * camera.zoom;
    const area = {
      x: (camera.x - this.x) / this.scale - screen.width / 2 / scale,
      y: (camera.y - this.y) / this.scale - screen.height / 2 / scale,
      width: screen.width / scale,
      height: screen.height / scale,
    };
    return Array.from(this.ranks).filter((rank, wire) => rank < LAST && passesThrough(this.tile, wire, area));
  }

  /** The references to bring out, on their way through this scope. */
  set traced(traced: readonly Traced[]) {
    this.#highlighted?.geometry.destroy();
    this.#highlighted?.destroy();
    this.#highlighted = undefined;
    this.#traced = traced;
  }

  contains(x: number, y: number): boolean {
    const { width, height } = this.tile;
    return x >= this.x && y >= this.y && x < this.x + width * this.scale && y < this.y + height * this.scale;
  }

  /** Follows the camera. `layer` is where scopes of this depth go. */
  show(camera: Camera, screen: Size, visibility: number, layer: Container) {
    if (!this.#container) {
      this.#container = this.#build();
      layer.addChild(this.#container);
    }
    if (this.#traced.length > 0 && !this.#highlighted) {
      this.#highlighted = wireMesh(tracedStrokes(this.tile, this.#traced), this.#materials);
      // On top of the other wires, but still behind the blocks.
      this.#container.addChildAt(this.#highlighted, 1);
    }
    this.#container.visible = true;
    this.#container.alpha = visibility;
    if (this.#wires) {
      const screens = (this.size * camera.zoom) / Math.sqrt(screen.width * screen.height);
      this.#wires.alpha = Math.min(1, Math.max(FAINTEST_WIRES, WIRES_FADE_FROM / screens));
    }
    this.#container.scale.set(this.scale * camera.zoom);
    this.#container.position.set(
      (this.x - camera.x) * camera.zoom + screen.width / 2,
      (this.y - camera.y) * camera.zoom + screen.height / 2,
    );
  }

  hide() {
    if (this.#container) {
      this.#container.visible = false;
    }
  }

  namesAreReadable(camera: Camera): boolean {
    return this.#largestName * this.scale * camera.zoom >= SMALLEST_LETTERS;
  }

  get hasNames(): boolean {
    return this.#names !== undefined;
  }

  set namesVisible(visible: boolean) {
    if (this.#names) {
      this.#names.visible = visible;
    }
  }

  buildNames() {
    const { tile } = this;
    const { letters } = this.#materials;
    const rects: number[] = [];
    const cells: number[] = [];
    const looks: number[] = [];
    const contents = new Map(this.inside.map((scope) => [scope.tile.id, scope.size / this.scale]));
    for (let block = 0; block < tile.styles.length; block++) {
      const [x, y, width, height] = tile.rects.subarray(block * 4, block * 4 + 4);
      const name = nameOf(tile, block);
      const title = tile.titles[block];
      const opens = contents.get(tile.ids[block]) ?? 0;
      const finish = (size: number, look: number) => {
        while (looks.length < rects.length / 2) {
          looks.push(size, look);
        }
      };
      const [size, left] = [title * NAME_HEIGHT, title * NAME_LEFT];
      letters.write(name, x + left, y + title * NAME_TOP, size, width - 2 * left, rects, cells);
      finish(size, opens);
      if (opens > 0) {
        const label = fitLabel(name, width * LABEL_WIDTH, height * LABEL_HEIGHT);
        label.size = Math.min(label.size, height * LARGEST_LABEL);
        for (const line of placeLabel(label, x + width / 2, y + height / 2)) {
          letters.write(line.text, line.x, line.y, label.size, width, rects, cells);
        }
        finish(label.size, -opens);
      }
    }
    const attributes = {
      aRect: new Float32Array(rects),
      aCell: new Float32Array(cells),
      aLook: new Float32Array(looks),
    };
    this.#names = squares(rects.length / 4, attributes, this.#materials, this.#materials.names);
    this.#container?.addChild(this.#names);
  }

  dropNames() {
    const names = this.#names;
    this.#names = undefined;
    names?.geometry.destroy();
    names?.destroy();
  }

  destroy() {
    for (const mesh of this.#container?.removeChildren() ?? []) {
      (mesh as Mesh<Geometry, Shader>).geometry.destroy();
      mesh.destroy();
    }
    this.#container?.destroy();
    this.#container = undefined;
    this.#wires = undefined;
    this.#highlighted = undefined;
    this.#names = undefined;
  }

  #build(): Container {
    const container = new Container();
    // Wires go first. If blocks leave no gap, some have to pass behind them.
    if (this.tile.wires.length > 0) {
      this.#wires = container.addChild(wireMesh(allStrokes(this.tile, this.ranks), this.#materials));
    }
    container.addChild(blockMesh(this.tile, this.#materials));
    return container;
  }
}

function blockMesh(tile: Tile, materials: Materials) {
  const count = tile.styles.length;
  const colors = new Uint8Array(count * 4);
  tile.styles.forEach((style, block) => {
    colors.set(blockColor(style), block * 4);
  });
  return squares(
    count,
    { aRect: Float32Array.from(tile.rects), aColor: colors },
    materials,
    materials.blocks,
  );
}

function wireMesh({ segments, widths, colors, ranks }: Strokes, materials: Materials) {
  const attributes = {
    aSegment: new Float32Array(segments),
    aWidth: new Float32Array(widths),
    aColor: new Uint8Array(colors),
    aRank: new Float32Array(ranks),
  };
  return squares(widths.length, attributes, materials, materials.wires);
}

/** A mesh that draws `count` squares. Each takes one entry from every attribute. */
function squares(
  count: number,
  attributes: Record<string, Float32Array | Uint8Array>,
  materials: Materials,
  shader: Shader,
) {
  const format = (data: Float32Array | Uint8Array): VertexFormat => {
    if (data instanceof Uint8Array) {
      return 'unorm8x4';
    }
    return data.length === count ? 'float32' : data.length === 2 * count ? 'float32x2' : 'float32x4';
  };
  const perSquare = Object.entries(attributes).map(([name, data]) => {
    const buffer = new Buffer({ data, usage: BufferUsage.VERTEX | BufferUsage.COPY_DST });
    return [name, { buffer, format: format(data), instance: true }];
  });
  const geometry = new Geometry({
    attributes: {
      aCorner: { buffer: materials.corners, format: 'float32x2' },
      ...Object.fromEntries(perSquare),
    },
    indexBuffer: materials.triangles,
    instanceCount: count,
  });
  return new Mesh<Geometry, Shader>({ geometry, shader });
}
