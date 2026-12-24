import { useCallback, useEffect, useRef, useState } from 'react';
import { checkFrames } from './frame-check';
import type { Opened } from './generated/Opened';
import type { Search } from './generated/Search';
import type { Settled } from './generated/Settled';
import {
  countUntidy,
  drawWires,
  finishFrameCheck,
  openFolder,
  tidyUp,
  trustFolder,
  undoTidyUp,
} from './host';
import { MapView } from './map/map-view';
import type { Tile } from './map/tile';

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
  const [selected, setSelected] = useState<string[]>([]);
  const [untidy, setUntidy] = useState(0);
  const [tidied, setTidied] = useState(false);

  /** Has language servers look at everything, or only at what may have changed. */
  const findWires = useCallback(async (everything = false) => {
    setAsking(false);
    setSearch({ done: 0, of: 0 });
    try {
      const found = await drawWires(everything, setSearch);
      if (found) {
        view.current?.show(found.tiles);
        setSettled(found.settled);
      }
    } finally {
      setSearch(undefined);
    }
  }, []);

  /** Reads the folder and shows its map, first the way it is known and then with all wires. */
  const load = useCallback(
    async (map: MapView, again = false) => {
      setSettled(undefined);
      setProblem(undefined);
      const { opened, tiles } = await openFolder(folder);
      if (view.current !== map) {
        return;
      }
      map.show(tiles);
      const sum = (count: (tile: Tile) => number) => tiles.reduce((sum, tile) => sum + count(tile), 0);
      setOpened({
        ...opened,
        blocks: sum((tile) => tile.styles.length),
        wires: sum((tile) => tile.wires.length),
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
    [folder, findWires],
  );

  useEffect(() => {
    let closed = false;
    const start = async () => {
      if (!parent.current) {
        return;
      }
      const map = await MapView.create(parent.current);
      if (closed) {
        map.destroy();
        return;
      }
      view.current = map;
      map.onSelect = setSelected;
      const started = performance.now();
      const shown = await load(map);
      if (measure && !closed && shown !== undefined) {
        map.draw();
        const wiresMs = performance.now() - started;
        await finishFrameCheck(await checkFrames(map, shown - started, wiresMs));
      }
    };
    start().catch((error) => setProblem(String(error)));
    return () => {
      closed = true;
      view.current?.destroy();
      view.current = undefined;
    };
  }, [load, measure]);

  useEffect(() => {
    setUntidy(0);
    setTidied(false);
    // Counting takes a moment, and nobody waits for it. A folder that was closed meanwhile has none.
    if (settled) {
      countUntidy().then(setUntidy, () => {});
    }
  }, [settled]);

  const attempt = (work: Promise<unknown>) => work.catch((error) => setProblem(String(error)));
  const trust = () => attempt(trustFolder().then(() => findWires()));
  const refresh = () => view.current && attempt(load(view.current, true));
  const tidy = async (change: () => Promise<Tile[]>) => {
    view.current?.show(await change());
    setTidied(change === tidyUp);
  };
  // Finding wires checks everything again, so its warnings replace the first ones.
  const warnings = settled?.warnings ?? opened?.warnings ?? [];

  return (
    <>
      <div ref={parent} className="map" />
      {opened?.files === 0 && (
        <main className="welcome">
          <h2>There is no C#, TypeScript, JavaScript or Vue code in this folder</h2>
          <p>{warnings.join(' ')}</p>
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
          <button type="button" onClick={trust}>
            Trust it and find the wires
          </button>
          <button type="button" className="quiet" onClick={() => setAsking(false)}>
            Not now
          </button>
        </section>
      )}
      {selected.length > 0 && <output className="selected">{selected.join(' › ')}</output>}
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
        {warnings.length > 0 && (
          <details>
            <summary>{warnings.length === 1 ? '1 warning' : `${warnings.length} warnings`}</summary>
            <ul>
              {warnings.map((warning) => (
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
