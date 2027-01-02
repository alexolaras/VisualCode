import { Application, Container, Graphics, Ticker } from 'pixi.js';
import type { Traced } from '../generated/Traced';
import { approach, lastInBudget, rankWires } from './budget';
import { type Area, type Camera, flight, overview, pan, pointAt, zoomAt } from './camera';
import { CodeLayer, type CodePlace, type OpenLine, type ReadCode } from './code-layer';
import { Letters } from './letters';
import { isMostlyOpen, openness } from './opening';
import { BACKGROUND, blockColor, SELECTION } from './palette';
import { follow, type Path, pathTo } from './path';
import { Materials, ScopeView, type Text } from './scope-view';
import { countWires, type Tile } from './tile';

/** How many texts to keep, some of them for scopes that are not on the screen any more. */
const TEXTS_KEPT = 200;

/** The size of a unit of a scope, in pixels, from which on its blocks show their code. */
const CODE_FROM = 2;
/** Code stays until it is this much smaller, so that it does not flicker. */
const CODE_STAYS = 0.85;
/** At most this many blocks show their code at once: those that are closest to the middle. */
const MOST_CODE = 16;
/** Whoever zooms out until a block is narrower than this, in pixels, does not read its code any more. */
const NARROWEST_CODE = 240;
/** The size of a unit of the scope with the smallest blocks, in pixels, at which zooming in ends. */
const CLOSEST = 6;

/** The radius of the corners of a block, in units of its scope. The shader has it as well. */
const CORNER = 6;

/** A press that moves less than this many pixels is a click. */
const CLICK = 4;
/** How long it takes to fly somewhere, in milliseconds: a bit longer if it is far away. */
const FLIGHT = { least: 300, more: 100, most: 900 };

/** A block, by the scope it is in and its position there. */
interface Place {
  scope: ScopeView;
  block: number;
}

/** Where the camera flies to: a block, or all of the map. */
interface Goal {
  id: number | undefined;
  /** Whether to go so close that there is nothing else to see. */
  isInside: boolean;
}

/** The map: a canvas that draws scopes and lets people move around. */
export class MapView {
  #app: Application;
  #materials = new Materials(new Letters());
  /** By container. The outermost is the first. */
  #scopes = new Map<number, ScopeView>();
  /** One for each depth, so that contents are drawn on top of their containers. */
  #layers: Container[] = [];
  /** What the last picture was made of, and how much there was to see of each. */
  #shown = new Map<ScopeView, number>();
  /** How far each container in it was open, by its id. */
  #open = new Map<number, number>();
  /** Names and signatures that there are, those seen longest ago first. */
  #texts = new Set<Text>();
  #camera: Camera = { x: 0, y: 0, zoom: 1 };
  /** Whether anyone moved the map since all of it was shown. */
  #moved = false;
  #maxZoom = 1;
  #selected: Place | undefined;
  /** The scopes where references of the selected block are brought out. */
  #traced = new Set<ScopeView>();
  /** How many wires there are to choose from. */
  #wires = 0;
  /** The last rank that had full strength in the last picture. */
  #lastRank: number | undefined;
  /** When that was. */
  #drawn = 0;
  #frame = new Graphics();
  #flight = 0;
  #goal: Goal | undefined;
  #codes: CodeLayer;
  /** Called with the id of the selected block. Its wires need an answer through `trace`. */
  onSelect: (id: number | undefined) => void = () => {};
  /** Called when someone clicks on the number of a line of code. */
  onOpen: OpenLine = () => {};
  #scheduled: number | undefined;
  #listeners = new AbortController();

  static async create(parent: HTMLElement, readCode: ReadCode): Promise<MapView> {
    // It would ask for a new frame all the time, only to see if there is something to clean up. That
    // happens after drawing anyway, so `draw` moves it along.
    Ticker.system.autoStart = false;
    const app = new Application();
    await app.init({
      preference: 'webgl',
      background: BACKGROUND,
      resizeTo: parent,
      resolution: window.devicePixelRatio,
      autoDensity: true,
      // The shaders smooth their own edges, which costs less.
      antialias: false,
      // The map draws when something changes, not all the time.
      autoStart: false,
      sharedTicker: false,
    });
    parent.append(app.canvas);
    return new MapView(app, parent, readCode);
  }

  private constructor(app: Application, parent: HTMLElement, readCode: ReadCode) {
    this.#app = app;
    this.#codes = new CodeLayer(
      parent,
      readCode,
      (file, line) => this.onOpen(file, line),
      () => this.#schedule(),
    );
    this.#layer(0);
    app.renderer.on('resize', () => {
      if (!this.#moved) {
        this.showAll();
      }
      this.#schedule();
    });
    this.#followPointer(app.canvas, parent);
  }

  destroy() {
    this.#listeners.abort();
    if (this.#scheduled !== undefined) {
      cancelAnimationFrame(this.#scheduled);
    }
    this.#codes.destroy();
    this.#app.destroy({ removeView: true }, { children: true });
  }

  /** The size of the canvas in CSS pixels. */
  get screen() {
    const { width, height } = this.#app.screen;
    return { width, height };
  }

  get canvas(): HTMLCanvasElement {
    return this.#app.canvas;
  }

  get camera(): Camera {
    return this.#camera;
  }

  set camera(camera: Camera) {
    cancelAnimationFrame(this.#flight);
    this.#goal = undefined;
    this.#camera = camera;
    this.#moved = true;
    this.#schedule();
  }

  get scopes(): readonly ScopeView[] {
    return [...this.#scopes.values()];
  }

  /**
   * Shows these scopes instead of what was there before. Each must come after the one around it.
   *
   * Anyone who has moved the map keeps looking at the same container, even if it is now
   * somewhere else. Ids may have changed, so it is found by its name. If it is gone, the one around it
   * takes its place.
   */
  show(tiles: readonly Tile[]) {
    const middle = this.#moved ? this.#scopesInTheMiddle().reverse() : [];
    const places = middle.map((scope) => ({ scope, path: this.#pathTo(scope.tile.id) }));
    const selected = this.#selected && this.#pathTo(idOf(this.#selected));
    const withCode = new Map(this.#codes.ids.map((id) => [id, this.#pathTo(id)]));
    const open = [...this.#open].filter(([, share]) => isMostlyOpen(share)).map(([id]) => this.#pathTo(id));
    const earlier = [...this.#scopes.values()].map((scope) => ({
      scope,
      path: scope.isBuilt ? this.#pathTo(scope.tile.id) : undefined,
    }));
    const goal = this.#goal;
    const wayThere = goal?.id === undefined ? undefined : this.#pathTo(goal.id);
    this.#selected = undefined;
    this.#scopes.clear();
    this.#shown.clear();
    this.#open.clear();
    this.#texts.clear();
    this.#traced.clear();
    const ranks = rankWires(tiles);
    this.#wires = tiles.reduce((sum, tile) => sum + countWires(tile), 0);
    this.#lastRank = undefined;
    for (const [index, tile] of tiles.entries()) {
      const around = tile.parent === undefined ? undefined : this.#scopes.get(tile.parent);
      if (tile.parent !== undefined && !around) {
        throw new Error(`scope ${tile.id} arrived before scope ${tile.parent}, which contains it`);
      }
      this.#scopes.set(tile.id, new ScopeView(tile, ranks[index], around, this.#materials));
    }
    for (const { scope, path } of earlier) {
      const id = path && this.#follow(path);
      const now = id === undefined ? undefined : this.#scopes.get(id);
      now?.takeOver(scope);
      for (const text of now?.texts.filter((text) => text.isBuilt) ?? []) {
        this.#texts.add(text);
      }
      // Whatever is left of it.
      scope.destroy();
    }
    // Close enough to read the code of the smallest blocks.
    this.#maxZoom = CLOSEST / Math.min(1, ...tiles.map(({ id }) => this.#scopes.get(id)?.scale ?? 1));
    this.#codes.renew((id) => {
      const path = withCode.get(id);
      return path && this.#follow(path);
    });
    for (const path of open) {
      const id = this.#follow(path);
      if (id !== undefined) {
        this.#open.set(id, 1);
      }
    }
    if (selected) {
      const id = this.#follow(selected);
      this.#select(id === undefined ? undefined : this.#find(id));
    }
    const views = places.flatMap(({ scope, path }) => {
      const id = this.#follow(path);
      const after = id === undefined ? undefined : this.#scopes.get(id);
      return after ? [sameView(this.#camera, scope, after)] : [];
    });
    if (views.length > 0) {
      this.camera = views[0];
    } else {
      this.showAll();
    }
    const destination = wayThere && this.#follow(wayThere);
    if (goal && views.length > 0 && (!wayThere || destination !== undefined)) {
      // Nobody who is on the way somewhere wants to stop halfway.
      this.#flyTo({ ...goal, id: destination });
    }
  }

  showAll() {
    const [root] = this.#scopes.values();
    if (root && root.tile.ids.length > 0) {
      this.camera = overview({ x: 0, y: 0, ...sizeOf(root) }, this.screen);
      this.#moved = false;
    }
  }

  /** Brings out the references of a block on their whole way, if it is still the selected one. */
  trace(id: number, traced: readonly Traced[]) {
    if (!this.#selected || idOf(this.#selected) !== id) {
      return;
    }
    this.#forget();
    const byScope = new Map<number, Traced[]>();
    for (const each of traced) {
      const inScope = byScope.get(each.scope) ?? [];
      byScope.set(each.scope, inScope);
      inScope.push(each);
    }
    for (const [id, inScope] of byScope) {
      const scope = this.#scopes.get(id);
      if (scope) {
        scope.traced = inScope;
        this.#traced.add(scope);
      }
    }
    this.#schedule();
  }

  /** Selects a block and flies there. */
  goTo(id: number) {
    const place = this.#find(id);
    if (place) {
      this.#select(place);
      this.#flyTo({ id, isInside: false });
    }
  }

  /** Flies to a block and shows its code there, even if that hides what is inside. */
  read(id: number) {
    const place = this.#find(id);
    if (place) {
      this.#select(place);
      this.#codes.open(id);
      this.#flyTo({ id, isInside: true });
    }
  }

  /** Draws the current state at once. Tells whether something is missing or still changes. */
  draw(): boolean {
    const now = performance.now();
    const passed = now - this.#drawn;
    this.#drawn = now;
    const shown = new Map<ScopeView, number>();
    const open = new Map<number, number>();
    let missing: Text | undefined;
    let left = 0;
    const ranks: number[] = [];
    const visit = (scope: ScopeView, visibility: number) => {
      if (visibility === 0 || !scope.isOnScreen(this.#camera, this.screen)) {
        return;
      }
      shown.set(scope, visibility);
      const layer = this.#layer(scope.depth);
      scope.show(this.#camera, this.screen, visibility, layer);
      ranks.push(...scope.ranksInView(this.#camera, this.screen));
      for (const { size, tile } of scope.inside) {
        open.set(tile.id, openness(size * this.#camera.zoom, this.#open.get(tile.id), passed));
      }
      for (const text of scope.texts) {
        const readable = text.isReadable(this.#camera);
        text.visible = readable;
        if (readable && text.isBuilt) {
          // Moves it to the end, away from those that are dropped first.
          this.#texts.delete(text);
          this.#texts.add(text);
          text.follow(open);
        } else if (readable) {
          missing ??= text;
          left++;
        }
      }
      for (const inside of scope.inside) {
        visit(inside, visibility * (open.get(inside.tile.id) ?? 0));
      }
    };
    const [root] = this.#scopes.values();
    if (root) {
      visit(root, 1);
    }
    // While references are brought out, all other wires step back.
    const goal = this.#traced.size > 0 ? 0 : lastInBudget(ranks, this.#wires);
    this.#lastRank = approach(this.#lastRank ?? goal, goal, passed);
    this.#materials.lastRank = this.#lastRank;
    for (const scope of this.#shown.keys()) {
      if (!shown.has(scope)) {
        scope.hide();
      }
    }
    this.#shown = shown;
    this.#open = open;
    // One per frame keeps the movement smooth. All of them appear within a moment.
    if (missing) {
      missing.build();
      missing.follow(open);
      this.#texts.add(missing);
      const [oldest] = this.#texts;
      if (this.#texts.size > TEXTS_KEPT) {
        oldest.drop();
        this.#texts.delete(oldest);
      }
    }
    this.#drawFrame();
    Ticker.system.update(now);
    this.#app.render();
    const isCodeMissing = this.#codes.draw(this.#codeOnScreen(), this.#camera, this.screen);
    const isFading = [...open.values()].some((share) => share > 0 && share < 1);
    return left > 1 || this.#lastRank !== goal || isFading || isCodeMissing;
  }

  /** Where to show code: on the blocks that are large enough, and on the one that someone reads. */
  #codeOnScreen(): Map<number, CodePlace> {
    const { zoom } = this.#camera;
    const found: { id: number; place: CodePlace; distance: number }[] = [];
    for (const [scope, visibility] of this.#shown) {
      const unit = scope.scale * zoom;
      if (visibility < 1 || unit < CODE_FROM * CODE_STAYS) {
        continue;
      }
      for (const block of scope.leaves) {
        const id = scope.tile.ids[block];
        const isShown = this.#codes.isShown(id);
        const distance = this.#distanceTo(scope.areaOf(block));
        if (distance !== undefined && (isShown || unit >= CODE_FROM)) {
          // Those that are there already do not give way to others that are hardly any closer.
          found.push({ id, place: codePlace(scope, block), distance: distance * (isShown ? CODE_STAYS : 1) });
        }
      }
    }
    found.sort((a, b) => a.distance - b.distance);
    const places = new Map(found.slice(0, MOST_CODE).map(({ id, place }) => [id, place]));

    const { opened } = this.#codes;
    const read = opened === undefined ? undefined : this.#find(opened);
    if (opened !== undefined && read && this.#shown.has(read.scope)) {
      const place = codePlace(read.scope, read.block);
      if (this.#distanceTo(place.area) !== undefined && place.area.width * zoom >= NARROWEST_CODE) {
        places.set(opened, place);
      }
    }
    return places;
  }

  /** How many pixels an area is away from the middle of the screen, or `undefined` if it is not on it. */
  #distanceTo({ x, y, width, height }: Area): number | undefined {
    const { zoom } = this.#camera;
    const { screen } = this;
    const across = zoom * Math.max(0, x - this.#camera.x, this.#camera.x - x - width);
    const down = zoom * Math.max(0, y - this.#camera.y, this.#camera.y - y - height);
    return across < screen.width / 2 && down < screen.height / 2 ? Math.hypot(across, down) : undefined;
  }

  #layer(depth: number): Container {
    while (this.#layers.length <= depth) {
      this.#layers.push(this.#app.stage.addChild(new Container()));
      // Always on top.
      this.#app.stage.addChild(this.#frame);
    }
    return this.#layers[depth];
  }

  /** Moves the camera somewhere else in a way that people can follow. */
  #flyTo(goal: Goal) {
    const place = goal.id === undefined ? undefined : this.#find(goal.id);
    const [root] = this.#scopes.values();
    const target = place
      ? this.#closeUp(place, goal.isInside)
      : overview({ x: 0, y: 0, ...sizeOf(root) }, this.screen);
    const { cameraAt, length } = flight(this.#camera, target, this.screen);
    const duration = Math.min(FLIGHT.most, FLIGHT.least + FLIGHT.more * length);
    const started = performance.now();
    const calm = matchMedia('(prefers-reduced-motion: reduce)').matches;
    const step = () => {
      const progress = calm ? 1 : Math.min(1, (performance.now() - started) / duration);
      this.camera = progress === 1 ? target : cameraAt(progress * progress * (3 - 2 * progress));
      if (progress < 1) {
        this.#goal = goal;
        this.#flight = requestAnimationFrame(step);
      }
    };
    step();
  }

  /** Where to look to see a block among its neighbors, or with all that is inside. */
  #closeUp({ scope, block }: Place, isInside = false): Camera {
    const { x, y, zoom } = overview(scope.areaOf(block), this.screen);
    if (!scope.leaves.includes(block)) {
      return { x, y, zoom };
    }
    return { x, y, zoom: Math.min(isInside ? zoom : zoom / 4, CLOSEST / scope.scale) };
  }

  /** The way to a block, or to the outermost container. */
  #pathTo(id: number): Path {
    const place = this.#find(id);
    return place ? pathTo(place.scope.tile, id, (id) => this.#scopes.get(id)?.tile) : [];
  }

  #follow(path: Path): number | undefined {
    const [root] = this.#scopes.values();
    return root && follow(path, root.tile, (id) => this.#scopes.get(id)?.tile);
  }

  #find(id: number): Place | undefined {
    for (const scope of this.#scopes.values()) {
      const block = scope.tile.ids.indexOf(id);
      if (block >= 0) {
        return { scope, block };
      }
    }
    return undefined;
  }

  /** The innermost block that can be seen at a point on the screen. */
  #blockAt(screenX: number, screenY: number): Place | undefined {
    const { x, y } = pointAt(this.#camera, this.screen, screenX, screenY);
    let found: Place | undefined;
    let [scope]: (ScopeView | undefined)[] = [...this.#scopes.values()];
    while (scope) {
      const block = scope.blockAt(x, y);
      if (block === undefined) {
        break;
      }
      found = { scope, block };
      const id = idOf(found);
      // Contents that only begin to appear are not what people click on.
      scope = isMostlyOpen(this.#open.get(id))
        ? scope.inside.find((inside) => inside.tile.id === id)
        : undefined;
    }
    return found;
  }

  #select(place: Place | undefined) {
    if (place && this.#selected && idOf(place) === idOf(this.#selected)) {
      // Its wires are there already.
      return;
    }
    this.#forget();
    this.#selected = place;
    this.onSelect(place && idOf(place));
    this.#schedule();
  }

  /** Puts all wires back into the background. */
  #forget() {
    for (const scope of this.#traced) {
      scope.traced = [];
    }
    this.#traced.clear();
  }

  #drawFrame() {
    this.#frame.clear();
    if (this.#selected && this.#shown.has(this.#selected.scope)) {
      const { scope, block } = this.#selected;
      const { x, y, width, height } = scope.areaOf(block);
      const { zoom } = this.#camera;
      const left = (x - this.#camera.x) * zoom + this.screen.width / 2;
      const top = (y - this.#camera.y) * zoom + this.screen.height / 2;
      this.#frame.roundRect(left, top, width * zoom, height * zoom, Math.max(3, CORNER * scope.scale * zoom));
      this.#frame.stroke({ width: 2, color: SELECTION });
    }
  }

  /** The open scopes at the center of the screen, the outermost first. */
  #scopesInTheMiddle(): ScopeView[] {
    const { x, y } = this.#camera;
    const found: ScopeView[] = [];
    let [next]: (ScopeView | undefined)[] = [...this.#scopes.values()];
    while (next) {
      found.push(next);
      next = next.inside.find((scope) => this.#shown.has(scope) && scope.contains(x, y));
    }
    return found;
  }

  #schedule() {
    this.#scheduled ??= requestAnimationFrame(() => {
      this.#scheduled = undefined;
      if (this.draw()) {
        this.#schedule();
      }
    });
  }

  #followPointer(canvas: HTMLCanvasElement, parent: HTMLElement) {
    const { signal } = this.#listeners;
    // Events that begin on some code have other offsets.
    const placeOf = ({ clientX, clientY }: MouseEvent) => {
      const { left, top } = canvas.getBoundingClientRect();
      return [clientX - left, clientY - top] as const;
    };
    let pressed = { x: 0, y: 0 };
    canvas.addEventListener(
      'pointerdown',
      (event) => {
        canvas.setPointerCapture(event.pointerId);
        pressed = { x: event.offsetX, y: event.offsetY };
      },
      { signal },
    );
    canvas.addEventListener(
      'pointerup',
      ({ offsetX, offsetY }) => {
        if (Math.hypot(offsetX - pressed.x, offsetY - pressed.y) < CLICK) {
          const place = this.#blockAt(offsetX, offsetY);
          this.#select(place);
          this.#codes.enter(place && idOf(place));
        }
      },
      { signal },
    );
    // Unlike a double click, this also works if the first click has put some code under the mouse.
    parent.addEventListener(
      'click',
      (event) => {
        if (event.detail !== 2 || this.#codes.owns(event)) {
          return;
        }
        const place = this.#blockAt(...placeOf(event));
        if (!place) {
          this.#flyTo({ id: undefined, isInside: false });
        } else if (place.scope.leaves.includes(place.block)) {
          this.read(idOf(place));
        } else {
          this.#flyTo({ id: idOf(place), isInside: true });
        }
      },
      { signal },
    );
    canvas.addEventListener(
      'pointermove',
      (event) => {
        if (canvas.hasPointerCapture(event.pointerId)) {
          this.camera = pan(this.#camera, event.movementX, event.movementY);
        }
      },
      { signal },
    );
    parent.addEventListener(
      'wheel',
      (event) => {
        if (this.#codes.scrolls(event)) {
          return;
        }
        event.preventDefault();
        // Pinching on a touchpad arrives as a wheel with the control key, in smaller steps.
        const speed = event.ctrlKey ? 0.01 : 0.0015;
        const factor = Math.exp(-event.deltaY * speed);
        this.camera = zoomAt(this.#camera, this.screen, ...placeOf(event), factor, this.#maxZoom);
      },
      { signal, passive: false },
    );
  }
}

const idOf = ({ scope, block }: Place) => scope.tile.ids[block];

const codePlace = (scope: ScopeView, block: number): CodePlace => ({
  area: scope.areaOf(block),
  unit: scope.scale,
  color: blockColor(scope.tile.styles[block]),
});

const sizeOf = ({ tile }: ScopeView) => ({ width: tile.width, height: tile.height });

/** Where to look to see one scope the way the camera showed another. */
export function sameView(
  camera: Camera,
  before: Pick<ScopeView, 'x' | 'y' | 'scale' | 'tile'>,
  after: Pick<ScopeView, 'x' | 'y' | 'scale' | 'tile'>,
): Camera {
  const size = ({ scale, tile }: typeof before) => scale * Math.sqrt(tile.width * tile.height);
  const across = (camera.x - before.x) / (before.scale * before.tile.width);
  const down = (camera.y - before.y) / (before.scale * before.tile.height);
  return {
    x: after.x + across * after.scale * after.tile.width,
    y: after.y + down * after.scale * after.tile.height,
    zoom: (camera.zoom * size(before)) / size(after),
  };
}
