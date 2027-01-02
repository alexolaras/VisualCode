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
import type { Letters } from './letters';
import { blockColor } from './palette';
import {
  BLOCK_FRAGMENT,
  BLOCK_VERTEX,
  LETTER_FRAGMENT,
  LETTER_VERTEX,
  SMALLEST_LETTERS,
  WIRE_FRAGMENT,
  WIRE_VERTEX,
} from './shaders';
import type { Tile } from './tile';
import { allStrokes, type Strokes, tracedStrokes } from './wires';
import {
  largestName,
  largestSignature,
  type Part,
  type Writing,
  writeNames,
  writeSignatures,
} from './writing';

/** How strong signatures are. They must not compete with names. */
const SIGNATURE_OPACITY = 0.7;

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
 * Draws one scope: its blocks, wires, names and signatures each take a single draw call.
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
  /** Its names and its signatures. */
  readonly texts: readonly Text[];
  readonly #materials: Materials;
  #leaves: readonly number[] | undefined;
  #container: Container | undefined;
  #wires: Mesh<Geometry, Shader> | undefined;
  #traced: readonly Traced[] = [];
  /** The same as something to look at. */
  #highlighted: Mesh<Geometry, Shader> | undefined;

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
    const { letters } = materials;
    this.texts = [
      new Text(this, materials, largestName(tile), 1, () => writeNames(tile, this.containers, letters)),
      new Text(this, materials, largestSignature(tile), SIGNATURE_OPACITY, () =>
        writeSignatures(tile, this.containers, letters),
      ),
    ];
    around?.inside.push(this);
  }

  isOnScreen(camera: Camera, screen: Size): boolean {
    const scale = this.scale * camera.zoom;
    const x = (this.x - camera.x) * camera.zoom + screen.width / 2;
    const y = (this.y - camera.y) * camera.zoom + screen.height / 2;
    const { width, height } = this.tile;
    return x < screen.width && y < screen.height && x + width * scale > 0 && y + height * scale > 0;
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

  /** The ids of its blocks that have something inside. */
  get containers(): ReadonlySet<number> {
    return new Set(this.inside.map((scope) => scope.tile.id));
  }

  /** The blocks that have nothing inside, by their position. */
  get leaves(): readonly number[] {
    if (!this.#leaves) {
      const { containers } = this;
      this.#leaves = Array.from(this.tile.ids.keys()).filter(
        (block) => !containers.has(this.tile.ids[block]),
      );
    }
    return this.#leaves;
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

  /**
   * Follows the camera. `visibility` is how much there is to see of it, from 0 to 1, and `layer` is
   * where scopes of this depth go.
   */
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

  /** Whether there is something to look at, on the screen or not. */
  get isBuilt(): boolean {
    return this.#container !== undefined;
  }

  /**
   * Goes on with what there is to see of the same scope on an earlier map, as far as it still looks the
   * same. Writing takes a moment, and while the code changes, nothing should flicker.
   */
  takeOver(before: ScopeView) {
    const container = before.#container;
    if (!container || before.depth !== this.depth || !haveSameBlocks(before.tile, this.tile)) {
      return;
    }
    before.#container = undefined;
    this.#container = container;
    before.traced = [];
    // The ranks can be others, even if the wires are the same.
    before.#wires?.geometry.destroy();
    before.#wires?.destroy();
    before.#wires = undefined;
    this.#addWires(container);
    const isSame = haveSameText(before, this);
    for (const [index, text] of before.texts.entries()) {
      if (isSame) {
        this.texts[index].takeOver(text);
      } else {
        text.drop();
      }
    }
  }

  hide() {
    if (this.#container) {
      this.#container.visible = false;
    }
  }

  destroy() {
    this.texts.forEach((text) => {
      text.drop();
    });
    for (const mesh of this.#container?.removeChildren() ?? []) {
      (mesh as Mesh<Geometry, Shader>).geometry.destroy();
      mesh.destroy();
    }
    this.#container?.destroy();
    this.#container = undefined;
    this.#wires = undefined;
    this.#highlighted = undefined;
  }

  /** Adds something on top of the blocks. */
  add(mesh: Mesh<Geometry, Shader>) {
    this.#container?.addChild(mesh);
  }

  #build(): Container {
    const container = new Container();
    container.addChild(blockMesh(this.tile, this.#materials));
    this.#addWires(container);
    return container;
  }

  /** Wires go first. If blocks leave no gap, some have to pass behind them. */
  #addWires(container: Container) {
    if (this.tile.wires.length > 0) {
      this.#wires = wireMesh(allStrokes(this.tile, this.ranks), this.#materials);
      container.addChildAt(this.#wires, 0);
    }
  }
}

const areEqual = (a: ArrayLike<number>, b: ArrayLike<number>) =>
  a.length === b.length && Array.prototype.every.call(a, (each, index) => each === b[index]);

const haveSameBlocks = (a: Tile, b: Tile) => areEqual(a.rects, b.rects) && areEqual(a.styles, b.styles);

/** Given two scopes with the same blocks. */
function haveSameText(a: ScopeView, b: ScopeView): boolean {
  return (
    areEqual(a.leaves, b.leaves) &&
    areEqual(a.tile.titles, b.tile.titles) &&
    areEqual(a.tile.nameEnds, b.tile.nameEnds) &&
    areEqual(a.tile.signatureEnds, b.tile.signatureEnds) &&
    areEqual(a.tile.text, b.tile.text)
  );
}

/**
 * Text on the blocks of a scope.
 *
 * It takes time and memory, so there is none until people get close enough to read it.
 */
export class Text {
  #mesh: Mesh<Geometry, Shader> | undefined;
  /** What depends on whether a container is open, and how far it was in the last picture. */
  #parts: (Part & { openness?: number })[] = [];

  constructor(
    readonly scope: ScopeView,
    readonly materials: Materials,
    /** The size of its largest letters, in the coordinates of the scope. Zero if there are none. */
    readonly largest: number,
    readonly opacity: number,
    readonly write: () => Writing,
  ) {}

  isReadable(camera: Camera): boolean {
    return this.largest * this.scope.scale * camera.zoom >= SMALLEST_LETTERS;
  }

  get isBuilt(): boolean {
    return this.#mesh !== undefined;
  }

  set visible(visible: boolean) {
    if (this.#mesh) {
      this.#mesh.visible = visible;
    }
  }

  build() {
    const { rects, cells, sizes, parts } = this.write();
    const attributes = {
      aRect: new Float32Array(rects),
      aCell: new Float32Array(cells),
      aSize: new Float32Array(sizes),
      aOpacity: new Float32Array(sizes.length).fill(1),
    };
    this.#parts = parts;
    this.#mesh = squares(sizes.length, attributes, this.materials, this.materials.names);
    this.#mesh.alpha = this.opacity;
    this.scope.add(this.#mesh);
  }

  /** Goes on with the same text of an earlier scope. The blocks there can have had other ids. */
  takeOver(before: Text) {
    this.#mesh = before.#mesh;
    const ids = before.scope.tile.ids;
    const after = new Map(Array.from(ids, (id, block) => [id, this.scope.tile.ids[block]]));
    this.#parts = before.#parts.map((part) => ({ ...part, id: after.get(part.id) ?? part.id }));
    before.#mesh = undefined;
  }

  /** Shows what belongs to open or to closed containers. `openness` has all of them, by their ids. */
  follow(openness: ReadonlyMap<number, number>) {
    const changed = this.#parts.filter((part) => part.openness !== openness.get(part.id));
    const buffer = this.#mesh?.geometry.getBuffer('aOpacity');
    if (!buffer || changed.length === 0) {
      return;
    }
    for (const part of changed) {
      const open = openness.get(part.id) ?? 0;
      buffer.data.fill(part.whenOpen ? open : 1 - open, part.from, part.to);
      part.openness = open;
    }
    buffer.update();
  }

  drop() {
    this.#mesh?.geometry.destroy();
    this.#mesh?.destroy();
    this.#mesh = undefined;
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
