import { useCallback, useEffect, useRef, useState } from 'react';
import { checkFrames } from './frame-check';
import type { Opened } from './generated/Opened';
import type { Search } from './generated/Search';
import type { Settled } from './generated/Settled';
import { drawWires, finishFrameCheck, openFolder, trustFolder } from './host';
import { MapView } from './map/map-view';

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
  const [opened, setOpened] = useState<Opened & { blocks: number }>();
  const [search, setSearch] = useState<Search>();
  const [settled, setSettled] = useState<Settled>();
  const [asking, setAsking] = useState(false);
  const [problem, setProblem] = useState<string>();
  const [selected, setSelected] = useState<string[]>([]);

  const findWires = useCallback(async () => {
    setAsking(false);
    setSearch({ done: 0, of: 0 });
    try {
      const found = await drawWires(setSearch);
      if (found) {
        view.current?.show(found.tiles);
        setSettled(found.settled);
      }
    } finally {
      setSearch(undefined);
    }
  }, []);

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
      const { opened, tiles } = await openFolder(folder);
      if (closed) {
        return;
      }
      map.show(tiles);
      map.draw();
      const blocksMs = performance.now() - started;
      const blocks = tiles.reduce((sum, tile) => sum + tile.styles.length, 0);
      setOpened({ ...opened, blocks });
      if (opened.files === 0) {
        return;
      }
      if (!opened.trusted) {
        setAsking(true);
        return;
      }
      await findWires();
      if (measure && !closed) {
        map.draw();
        const wiresMs = performance.now() - started;
        await finishFrameCheck(await checkFrames(map, blocksMs, wiresMs));
      }
    };
    start().catch((error) => setProblem(String(error)));
    return () => {
      closed = true;
      view.current?.destroy();
      view.current = undefined;
    };
  }, [folder, findWires, measure]);

  const trust = () =>
    trustFolder()
      .then(findWires)
      .catch((error) => setProblem(String(error)));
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
            This is the map without wires. To find those, language servers have to look at the folder, and
            they may run programs that they find there.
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
            Finding wires <progress value={search.done} max={search.of || 1} />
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
        <button type="button" className="quiet last" onClick={onChoose}>
          Open a folder…
        </button>
      </footer>
    </>
  );
}
