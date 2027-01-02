import { EditorState } from '@codemirror/state';
import { Decoration, EditorView, lineNumbers, WidgetType } from '@codemirror/view';
import type { Excerpt } from '../generated/Excerpt';
import type { Area, Camera, Size } from './camera';
import { type Code, fileAt, hangingIndent, join, placeOn, TAB } from './code';
import css from './code.css?inline';
import type { Color } from './palette';

/** How many panels to keep, some of them for blocks that are not on the screen any more. */
const KEPT = 40;
/** How long panels take to disappear, in milliseconds, with a bit to spare. */
const FADING = 200;
/** How long a double click may take. */
const DOUBLE_CLICK = 500;

/** Where the code of a block goes. */
export interface CodePlace {
  /** The block, in root coordinates. */
  area: Area;
  /** The length of a unit of its scope, in the same coordinates. */
  unit: number;
  color: Color;
}

/** Returns the code of some blocks, in the same order. */
export type ReadCode = (ids: number[]) => Promise<Excerpt[][]>;

/** Called when someone clicks on the number of a line. */
export type OpenLine = (file: string, line: number) => void;

/**
 * The code of blocks, on top of the canvas.
 *
 * The mouse passes through to the map, except in the one that someone has clicked on.
 */
export class CodeLayer {
  readonly #host = document.createElement('div');
  /**
   * CodeMirror adds its styles to a shadow tree in a way that needs no exception from the content
   * security policy.
   */
  readonly #root = this.#host.attachShadow({ mode: 'open' });
  /** By block, those shown longest ago first. */
  #panels = new Map<number, Panel>();
  #entered: Panel | undefined;
  #enteredAt = 0;
  #opened: number | undefined;
  /** How many maps there were before this one. */
  #maps = 0;
  #listeners = new AbortController();

  constructor(
    parent: HTMLElement,
    readonly read: ReadCode,
    readonly onOpen: OpenLine,
    /** Called when there is something new to draw. */
    readonly onChange: () => void,
  ) {
    const styles = new CSSStyleSheet();
    styles.replaceSync(css);
    this.#root.adoptedStyleSheets = [styles];
    parent.append(this.#host);
    const { signal } = this.#listeners;
    window.addEventListener('keydown', ({ key }) => key === 'Escape' && this.enter(undefined), { signal });
    // The second half of a double click is for the map as well. It must not select a word.
    const ignore = (event: Event) => {
      if (this.#hasJustEntered()) {
        event.preventDefault();
        event.stopPropagation();
      }
    };
    this.#root.addEventListener('mousedown', ignore, { capture: true, signal });
  }

  destroy() {
    this.#listeners.abort();
    this.renew(() => undefined);
    this.#host.remove();
  }

  /** All blocks that have a panel, even if nobody sees it. */
  get ids(): number[] {
    return [...this.#panels.keys()];
  }

  /**
   * The block that someone asked to read. Its code goes on top of what is inside, and gets the mouse
   * as soon as it is there.
   */
  get opened(): number | undefined {
    return this.#opened;
  }

  open(id: number) {
    this.enter(undefined);
    this.#opened = id;
    this.onChange();
  }

  /**
   * Goes on with a new map, where blocks may have other ids or be gone. Code that has not changed
   * stays the way it is, so that people can go on reading.
   */
  renew(idAfter: (id: number) => number | undefined) {
    const before = [...this.#panels];
    this.#panels.clear();
    for (const [id, panel] of before) {
      const after = idAfter(id);
      if (after !== undefined) {
        this.#panels.set(after, panel);
        continue;
      }
      panel.destroy();
      if (panel === this.#entered) {
        this.#entered = undefined;
      }
    }
    this.#opened = this.#opened === undefined ? undefined : idAfter(this.#opened);
    this.#maps++;
    this.#fetch(this.ids);
  }

  isShown(id: number): boolean {
    return this.#panels.get(id)?.isShown ?? false;
  }

  /** Shows the code of these blocks and no others. Tells whether some of it is still to be drawn. */
  draw(places: ReadonlyMap<number, CodePlace>, camera: Camera, screen: Size): boolean {
    const missing: number[] = [];
    for (const [id, place] of places) {
      let panel = this.#panels.get(id);
      if (!panel) {
        panel = new Panel(this.#root, place, this.onOpen);
        missing.push(id);
      }
      panel.at = place;
      // Moves it to the end, away from those that are dropped first.
      this.#panels.delete(id);
      this.#panels.set(id, panel);
    }
    this.#fetch(missing);

    let left = 0;
    for (const [id, panel] of this.#panels) {
      if (places.has(id) && panel.isWaiting) {
        // One per frame keeps the movement smooth. It fades in from the next one on.
        if (left === 0) {
          panel.build();
          panel.place(camera, screen);
        }
        left++;
      } else {
        panel.isShown = places.has(id);
        if (panel.isVisible) {
          panel.place(camera, screen);
        }
      }
      const isOpened = id === this.#opened;
      panel.isOnTop = isOpened;
      if (panel === this.#entered && !panel.isShown) {
        this.enter(undefined);
      } else if (isOpened && panel.isShown) {
        this.enter(id);
      }
    }
    for (const [id, panel] of this.#panels) {
      if (this.#panels.size <= KEPT) {
        break;
      }
      panel.destroy();
      this.#panels.delete(id);
    }
    return left > 0;
  }

  /** Gives the mouse to the code of a block, if there is any on the screen. */
  enter(id: number | undefined) {
    if (id !== this.#opened) {
      this.#opened = undefined;
      this.onChange();
    }
    const panel = id === undefined ? undefined : this.#panels.get(id);
    const entered = panel?.isShown ? panel : undefined;
    if (entered !== this.#entered) {
      this.#entered?.leave();
      entered?.enter();
      this.#entered = entered;
      this.#enteredAt = performance.now();
    }
  }

  /** Whether an event is about the code that the mouse belongs to, and not about the map. */
  owns(event: Event): boolean {
    return event.target === this.#host && !this.#hasJustEntered();
  }

  /** The same for the wheel, which code that is completely visible has no use for. */
  scrolls(event: WheelEvent): boolean {
    return event.target === this.#host && !event.ctrlKey && this.#entered?.isScrollable === true;
  }

  #hasJustEntered(): boolean {
    return performance.now() - this.#enteredAt < DOUBLE_CLICK;
  }

  async #fetch(ids: number[]) {
    if (ids.length === 0) {
      return;
    }
    const map = this.#maps;
    const code = await this.read(ids);
    // Otherwise there is a new map by now, and the question has been asked again.
    if (map === this.#maps) {
      ids.forEach((id, index) => {
        this.#panels.get(id)?.write(code[index]);
      });
      this.onChange();
    }
  }
}

/** The code of one block. */
class Panel {
  /** `undefined` until it arrives. */
  #code: Code | undefined;
  readonly #element = document.createElement('div');
  #editor: EditorView | undefined;
  /** Whether someone may have scrolled it. */
  #isTouched = false;
  #leftAt = Number.NEGATIVE_INFINITY;

  constructor(
    readonly root: ShadowRoot,
    public at: CodePlace,
    readonly onOpen: OpenLine,
  ) {
    this.#element.className = 'panel';
    this.#element.style.setProperty('--color', `rgb(${at.color.slice(0, 3).join(' ')})`);
  }

  /** Whether there is some code that nobody can see yet. */
  get isWaiting(): boolean {
    return this.#code !== undefined && this.#code.text !== '' && !this.#editor;
  }

  get isShown(): boolean {
    return this.#element.classList.contains('shown');
  }

  set isShown(isShown: boolean) {
    if (this.isShown && !isShown) {
      this.#leftAt = performance.now();
    }
    this.#element.classList.toggle('shown', isShown && this.#editor !== undefined);
  }

  set isOnTop(isOnTop: boolean) {
    this.#element.classList.toggle('on-top', isOnTop);
  }

  /** Whether there is something to see, even if it is only fading away. */
  get isVisible(): boolean {
    return this.isShown || performance.now() - this.#leftAt < FADING;
  }

  get isScrollable(): boolean {
    const scroller = this.#editor?.scrollDOM;
    return scroller !== undefined && scroller.scrollHeight > scroller.clientHeight;
  }

  write(excerpts: readonly Excerpt[]) {
    const code = join(excerpts);
    if (JSON.stringify(code) !== JSON.stringify(this.#code)) {
      this.#code = code;
      this.#editor?.destroy();
      this.#editor = undefined;
    }
  }

  build() {
    if (this.#code) {
      this.root.append(this.#element);
      this.#editor = new EditorView({
        state: stateOf(this.#code, this.onOpen),
        parent: this.#element,
        root: this.root,
      });
    }
  }

  place(camera: Camera, screen: Size) {
    const { x, y, width, height } = placeOn(screen, camera, this.at.area);
    // Letters are sharp only if they begin at a whole pixel.
    const whole = (length: number) => `${Math.round(length * devicePixelRatio) / devicePixelRatio}px`;
    const { style } = this.#element;
    style.transform = `translate(${whole(x)}, ${whole(y)})`;
    const size = [whole(width), whole(height)];
    if (style.width !== size[0] || style.height !== size[1]) {
      [style.width, style.height] = size;
      style.setProperty('--unit', `${this.at.unit * camera.zoom}px`);
      this.#showStart();
    }
  }

  /**
   * People must see what a block is. If comments leave no room for that, they are above, and can be
   * reached by scrolling.
   */
  #showStart() {
    const start = this.#code?.start ?? 0;
    if (this.#isTouched || start === 0) {
      return;
    }
    this.#editor?.requestMeasure({
      key: this,
      read: (editor) => {
        const { top, bottom } = editor.lineBlockAt(start);
        return bottom <= editor.scrollDOM.clientHeight ? 0 : top;
      },
      write: (top, editor) => {
        editor.scrollDOM.scrollTop = top;
      },
    });
  }

  enter() {
    this.#isTouched = true;
    this.#element.classList.add('entered');
  }

  leave() {
    this.#element.classList.remove('entered');
    getSelection()?.removeAllRanges();
  }

  destroy() {
    this.#editor?.destroy();
    this.#element.remove();
  }
}

function stateOf(code: Code, onOpen: OpenLine): EditorState {
  const { text, colors, numbers, files } = code;
  const names = (files.length > 1 ? files : []).map(({ at, name }) =>
    Decoration.widget({ widget: new FileName(name), block: true, side: -1 }).range(at),
  );
  const marks = colors.map(({ from, to, token }) => Decoration.mark({ class: token }).range(from, to));
  let at = 0;
  const lines = text.split('\n').map((line) => {
    const range = hanging(hangingIndent(line)).range(at);
    at += line.length + 1;
    return range;
  });
  return EditorState.create({
    doc: text,
    extensions: [
      EditorState.readOnly.of(true),
      EditorState.tabSize.of(TAB),
      EditorView.editable.of(false),
      EditorView.lineWrapping,
      EditorView.decorations.of(Decoration.set(marks)),
      EditorView.decorations.of(Decoration.set(lines)),
      EditorView.decorations.of(Decoration.set(names)),
      lineNumbers({
        formatNumber: (line) => String(numbers[line - 1] ?? ''),
        domEventHandlers: {
          click: ({ state: { doc } }, { from }, event) => {
            // The first half of a double click may have been for the map.
            if ((event as MouseEvent).detail === 1) {
              onOpen(fileAt(code, from), numbers[doc.lineAt(from).number - 1]);
            }
            return true;
          },
        },
      }),
    ],
  });
}

/** Moves everything after the first row of a line to the right. */
const hanging = (columns: number) =>
  Decoration.line({ attributes: { style: `text-indent: -${columns}ch; padding-left: ${columns}ch` } });

class FileName extends WidgetType {
  constructor(readonly name: string) {
    super();
  }

  override eq(other: FileName) {
    return other.name === this.name;
  }

  override toDOM() {
    const element = document.createElement('div');
    element.className = 'file';
    element.textContent = this.name;
    return element;
  }
}
