import { useCallback, useEffect, useRef, useState } from 'react';
import { checkFrames } from './frame-check';
import type { Opened } from './generated/Opened';
import type { Position } from './generated/Position';
import type { Search } from './generated/Search';
import type { Settled } from './generated/Settled';
import {
  countUntidy,
  drawWires,
  finishFrameCheck,
  openFolder,
  openInEditor,
  readCode,
  tidyUp,
  trace,
  trustFolder,
  undoTidyUp,
} from './host';
import { MapView } from './map/map-view';
import { countBlocks, countWires, type Tile } from './map/tile';
import { Sidebar } from './Sidebar';

interface Props {
  folder: string;
  onChoose: () => void;
  /** Measure how evenly the map moves, and close the window. */
  checkFrames: boolean;
}

/** The map of one folder, with everything around it. */
export function MapPage({ folder, onChoose, checkFrames: measure }: Props) {
  const parent = useRef<HTMLDivElement>(null);
  const view = useRef<MapView>(undefined);
  const [opened, setOpened] = useState<Opened & { blocks: number; wires: number }>();
  const [search, setSearch] = useState<Search>();
  const [settled, setSettled] = useState<Settled>();
  const [asking, setAsking] = useState(false);
  const [problem, setProblem] = useState<string>();
  const [selected, setSelected] = useState<number>();
  const [version, setVersion] = useState(0);
  const [untidy, setUntidy] = useState(0);
  const [tidied, setTidied] = useState(false);

  const show = useCallback((tiles: readonly Tile[]) => {
    view.current?.show(tiles);
    setVersion((version) => version + 1);
  }, []);
  const fail = useCallback((error: unknown) => setProblem(String(error)), []);
  const open = useCallback(
    (position: Position, editor?: string) => {
      setProblem(undefined);
      openInEditor(position, editor).catch(fail);
    },
    [fail],
  );

  /** Has language servers look at everything, or only at what may have changed. */
  const findWires = useCallback(
    async (everything = false) => {
      setAsking(false);
      setSearch({ done: 0, of: 0 });
      try {
        const found = await drawWires(everything, setSearch);
        if (found) {
          show(found.tiles);
          setSettled(found.settled);
        }
      } finally {
        setSearch(undefined);
      }
    },
    [show],
  );

  /** Reads the folder and shows its map, first the way it is known and then with all wires. */
  const load = useCallback(
    async (map: MapView, again = false) => {
      setSettled(undefined);
      setProblem(undefined);
      const { opened, tiles } = await openFolder(folder);
      if (view.current !== map) {
        return;
      }
      show(tiles);
      const sum = (count: (tile: Tile) => number) => tiles.reduce((sum, tile) => sum + count(tile), 0);
      setOpened({
        ...opened,
        blocks: sum(countBlocks),
        wires: sum(countWires),
      });
      map.draw();
      const shown = performance.now();
      if (opened.settled && !again) {
        setSettled(opened.settled);
      } else if (opened.files > 0 && opened.trusted) {
        await findWires(again);
      } else {
        setAsking(opened.files > 0);
      }
      return shown;
    },
    [folder, findWires, show],
  );

  useEffect(() => {
    let closed = false;
    const start = async () => {
      if (!parent.current) {
        return;
      }
      const read = async (ids: number[]) => {
        try {
          return await readCode(ids);
        } catch (error) {
          fail(error);
          return ids.map(() => []);
        }
      };
      const map = await MapView.create(parent.current, read);
      if (closed) {
        map.destroy();
        return;
      }
      view.current = map;
      map.onSelect = setSelected;
      map.onOpen = (file, line) => open({ file, line, column: 1 });
      const started = performance.now();
      const shown = await load(map);
      if (measure && !closed && shown !== undefined) {
        map.draw();
        const wiresMs = performance.now() - started;
        await finishFrameCheck(await checkFrames(map, shown - started, wiresMs));
      }
    };
    start().catch(fail);
    return () => {
      closed = true;
      view.current?.destroy();
      view.current = undefined;
    };
  }, [load, measure, fail, open]);

  useEffect(() => {
    setUntidy(0);
    setTidied(false);
    // Counting takes a moment, and nobody waits for it. A folder that was closed meanwhile has none.
    if (settled) {
      countUntidy().then(setUntidy, () => {});
    }
  }, [settled]);

  // biome-ignore lint/correctness/useExhaustiveDependencies: a new map has other wires
  useEffect(() => {
    if (selected !== undefined) {
      trace(selected).then((traced) => view.current?.trace(selected, traced), fail);
    }
  }, [selected, version, fail]);

  const attempt = (work: Promise<unknown>) => work.catch(fail);
  const trust = () => attempt(trustFolder().then(() => findWires()));
  const refresh = () => view.current && attempt(load(view.current, true));
  const tidy = async (change: () => Promise<Tile[]>) => {
    show(await change());
    setTidied(change === tidyUp);
  };
  // Finding wires checks everything again, so its warnings replace the first ones.
  const { missing = [], warnings = [] } = settled ?? opened ?? {};
  const all = [...missing, ...warnings];
  let label = all.length === 1 ? '1 warning' : `${all.length} warnings`;
  if (settled && missing.length > 0) {
    label = 'Wires are missing';
  }

  let note: string | undefined;
  if (search) {
    note = 'Still looking for wires, so this can change.';
  } else if (!settled) {
    note = 'Nobody has looked for all wires yet, so some may be missing here.';
  } else if (missing.length > 0) {
    note = 'Some wires are missing, maybe here too. The warning below the map says why.';
  }

  return (
    <>
      {opened?.files !== 0 && (
        <Sidebar
          selected={selected}
          version={version}
          note={note}
          onGo={(id) => view.current?.goTo(id)}
          onRead={(id) => view.current?.read(id)}
          onOpen={open}
          onProblem={fail}
        />
      )}
      <div ref={parent} className="map" />
      {opened?.files === 0 && (
        <main className="welcome">
          <h2>There is no C#, TypeScript, JavaScript or Vue code in this folder</h2>
          <p>{all.join(' ')}</p>
        </main>
      )}
      {asking && (
        <section className="question">
          <h2>Do you trust this folder?</h2>
          <p>{folder}</p>
          <p>
            This is the map without wires. To find them, language servers have to look at the folder, and they
            may run programs that they find there.
          </p>
          {missing.map((reason) => (
            <p key={reason} className="missing">
              {reason}
            </p>
          ))}
          <button type="button" onClick={trust}>
            Trust it and find the wires
          </button>
          <button type="button" className="quiet" onClick={() => setAsking(false)}>
            Not now
          </button>
        </section>
      )}
      <footer>
        <strong>{opened?.name ?? folder}</strong>
        {opened && (
          <span>
            {opened.files.toLocaleString()} files, {opened.blocks.toLocaleString()} blocks
          </span>
        )}
        {!opened && !problem && <span>Reading…</span>}
        {search && (
          <span className="search">
            {opened?.wires ? 'Checking wires' : 'Finding wires'}{' '}
            <progress value={search.done} max={search.of || 1} />
          </span>
        )}
        {settled && (
          <span>{Math.round((100 * settled.resolved) / (settled.references || 1))}% of references found</span>
        )}
        {opened && opened.files > 0 && !asking && !search && !settled && !problem && (
          <button type="button" className="quiet" onClick={() => setAsking(true)}>
            Find wires…
          </button>
        )}
        {settled && untidy > 0 && (
          <button
            type="button"
            className="quiet"
            title="Blocks stay where they are while the code changes. Some parts of the map have become hard to read that way, and this arranges them anew."
            onClick={() => attempt(tidy(tidied ? undoTidyUp : tidyUp))}
          >
            {tidied ? 'Undo tidying up' : 'Tidy up'}
          </button>
        )}
        {problem && <span className="problem">Something went wrong: {problem}</span>}
        {all.length > 0 && (
          <details>
            <summary>{label}</summary>
            <ul>
              {all.map((warning) => (
                <li key={warning}>{warning}</li>
              ))}
            </ul>
          </details>
        )}
        <span className="last">
          {opened && !search && !asking && (
            <button
              type="button"
              className="quiet"
              title="Reads the folder again and looks up all wires"
              onClick={refresh}
            >
              Refresh
            </button>
          )}
          <button type="button" className="quiet" onClick={onChoose}>
            Open a folder…
          </button>
        </span>
      </footer>
    </>
  );
}
