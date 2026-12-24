import { Buffer, BufferUsage, Container, Geometry, Mesh, Shader, type VertexFormat } from 'pixi.js';
import type { Area, Camera, Size } from './camera';
import { fitLabel, placeLabel } from './label';
import type { Letters } from './letters';
import { blockColor, WIRE, WIRE_IN, WIRE_OUT } from './palette';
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
  readonly wires = Shader.from({ gl: { vertex: WIRE_VERTEX, fragment: WIRE_FRAGMENT, name: 'wires' } });
  readonly names: Shader;

  constructor(readonly letters: Letters) {
    this.names = Shader.from({
      gl: { vertex: LETTER_VERTEX, fragment: LETTER_FRAGMENT, name: 'names' },
      resources: { uAtlas: letters.atlas, uSampler: letters.atlas.style },
    });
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
  /** The wires of the selected block. */
  #highlighted: Mesh<Geometry, Shader> | undefined;
  #names: Mesh<Geometry, Shader> | undefined;

  constructor(
    readonly tile: Tile,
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

  /** Brings out the wires of one block, or of none. */
  highlight(block: number | undefined) {
    this.#highlighted?.geometry.destroy();
    this.#highlighted?.destroy();
    this.#highlighted = undefined;
    const touches = (end: number, index: number) => index % 3 < 2 && end === block;
    if (block !== undefined && this.#container && this.tile.wires.some(touches)) {
      this.#highlighted = wireMesh(this.tile, this.#materials, block);
      // On top of the other wires, but still behind the blocks.
      this.#container.addChildAt(this.#highlighted, 1);
    }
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
    this.#container.visible = true;
    this.#container.alpha = visibility;
    if (this.#wires) {
      const screens = (this.size * camera.zoom) / Math.sqrt(screen.width * screen.height);
      const fading = Math.min(1, Math.max(FAINTEST_WIRES, WIRES_FADE_FROM / screens));
      this.#wires.alpha = fading * (this.#highlighted ? 0.4 : 1);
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
    // Wires go first, so that they pass behind the blocks between their ends.
    if (this.tile.wires.length > 0) {
      this.#wires = container.addChild(wireMesh(this.tile, this.#materials));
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

/**
 * Each wire is three straight lines: out to a gap between columns, along it, and in.
 *
 * With a block, only the wires that start or end there, in stronger colors.
 */
function wireMesh(tile: Tile, materials: Materials, only?: number) {
  const { rects, wires } = tile;
  const segments: number[] = [];
  const widths: number[] = [];
  const colors: number[] = [];
  for (let wire = 0; wire < wires.length / 3; wire++) {
    const [from, to, references] = wires.subarray(wire * 3, wire * 3 + 3);
    if (only !== undefined && from !== only && to !== only) {
      continue;
    }
    const color = only === undefined ? WIRE : from === only ? WIRE_OUT : WIRE_IN;
    const [fromX, fromY, fromWidth, fromHeight] = rects.subarray(from * 4, from * 4 + 4);
    const [toX, toY, toWidth, toHeight] = rects.subarray(to * 4, to * 4 + 4);
    const forward = fromX + fromWidth <= toX;
    const startX = forward ? fromX + fromWidth : fromX;
    const endX = forward ? toX : toX + toWidth;
    const startY = fromY + fromHeight / 2;
    const endY = toY + toHeight / 2;
    // Spread the turns, or all wires between two columns would share one line.
    const turn = startX + (forward ? 1 : -1) * (12 + (wire % 6) * 8);
    segments.push(startX, startY, turn, startY, turn, startY, turn, endY, turn, endY, endX, endY);
    const width = 1 + Math.log2(references) / 2;
    widths.push(width, width, width);
    colors.push(...color, ...color, ...color);
  }
  const attributes = {
    aSegment: new Float32Array(segments),
    aWidth: new Float32Array(widths),
    aColor: new Uint8Array(colors),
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
