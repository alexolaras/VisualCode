import { useCallback, useEffect, useRef, useState } from 'react';
import { checkFrames } from './frame-check';
import type { News } from './generated/News';
import type { Opened } from './generated/Opened';
import type { Position } from './generated/Position';
import {
  finishFrameCheck,
  openFolder,
  openInEditor,
  readCode,
  refresh,
  tidyUp,
  trace,
  trustFolder,
  undoTidyUp,
} from './host';
import { MapView } from './map/map-view';
import { countBlocks, countWires, type Tile } from './map/tile';
import { Sidebar } from './Sidebar';

/** Usually, wires follow the code so quickly that there is nothing to say about it. In milliseconds. */
const PATIENCE = 1000;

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
  const [opened, setOpened] = useState<Opened>();
  const [news, setNews] = useState<News>();
  /** How many blocks and wires there are on the map. */
  const [size, setSize] = useState({ blocks: 0, wires: 0 });
  const [trusted, setTrusted] = useState(false);
  const [asking, setAsking] = useState(false);
  const [problem, setProblem] = useState<string>();
  const [selected, setSelected] = useState<number>();
  /** Whether it takes longer than usual to look up what has changed. */
  const [late, setLate] = useState(false);

  const fail = useCallback((error: unknown) => setProblem(String(error)), []);
  const open = useCallback(
    (position: Position, editor?: string) => {
      setProblem(undefined);
      openInEditor(position, editor).catch(fail);
    },
    [fail],
  );

  useEffect(() => {
    let closed = false;
    const read = async (ids: number[]) => {
      try {
        return await readCode(ids);
      } catch (error) {
        fail(error);
        return ids.map(() => []);
      }
    };
    /** Shows the map from now on, and waits until it has all wires for the first time. */
    const follow = (map: MapView) =>
      new Promise<{ shown: number }>((resolve, reject) => {
        let shown = 0;
        const tell = (news: News, tiles: Tile[] | undefined) => {
          if (closed) {
            return;
          }
          if (tiles) {
            map.show(tiles);
            const sum = (count: (tile: Tile) => number) => tiles.reduce((sum, tile) => sum + count(tile), 0);
            setSize({ blocks: sum(countBlocks), wires: sum(countWires) });
          }
          setNews(news);
          if (shown === 0) {
            map.draw();
            shown = performance.now();
          }
          if (news.settled) {
            resolve({ shown });
          }
        };
        openFolder(folder, tell).then((opened) => {
          if (!closed) {
            setOpened(opened);
            setTrusted(opened.trusted);
            setAsking(!opened.trusted);
          }
        }, reject);
      });
    const start = async () => {
      if (!parent.current) {
        return;
      }
      const map = await MapView.create(parent.current, read);
      if (closed) {
        map.destroy();
        return;
      }
      view.current = map;
      map.onSelect = setSelected;
      map.onOpen = (file, line) => open({ file, line, column: 1 });
      const started = performance.now();
      const { shown } = await follow(map);
      if (measure && !closed) {
        map.draw();
        const wiresMs = performance.now() - started;
        await finishFrameCheck(await checkFrames(map, shown - started, wiresMs));
      }
    };
    start().catch((error) => closed || fail(error));
    return () => {
      closed = true;
      view.current?.destroy();
      view.current = undefined;
    };
  }, [folder, measure, fail, open]);

  const version = news?.version ?? 0;
  // biome-ignore lint/correctness/useExhaustiveDependencies: a new map has other wires
  useEffect(() => {
    let wanted = selected !== undefined;
    if (selected !== undefined) {
      trace(selected).then((traced) => wanted && view.current?.trace(selected, traced), fail);
    }
    return () => {
      wanted = false;
    };
  }, [selected, version, fail]);

  const isBehind = (news?.doubts ?? 0) > 0;
  useEffect(() => {
    const timer = isBehind ? setTimeout(() => setLate(true), PATIENCE) : undefined;
    return () => {
      clearTimeout(timer);
      setLate(false);
    };
  }, [isBehind]);

  const attempt = (work: Promise<unknown>) => {
    setProblem(undefined);
    work.catch(fail);
  };
  const trust = () => {
    setAsking(false);
    attempt(trustFolder().then(() => setTrusted(true)));
  };
  const { files = 0, settled = false, search, missing = [], warnings = [], untidy = 0 } = news ?? {};
  const all = [...missing, ...warnings];
  let label = all.length === 1 ? '1 warning' : `${all.length} warnings`;
  // Before the first search, that is only to be expected.
  if (missing.length > 0 && (settled || size.wires > 0)) {
    label = 'Wires are missing';
  }

  let note: string | undefined;
  if (!settled && !trusted) {
    note = 'Nobody has looked for all wires yet, so some may be missing here.';
  } else if (search && size.wires === 0) {
    note = 'Still looking for wires, so this can change.';
  } else if (late) {
    note = 'The code has just changed, and so may the wires.';
  } else if (missing.length > 0) {
    note = 'Some wires are missing, maybe here too. The warning below the map says why.';
  }

  return (
    <>
      {news?.files !== 0 && (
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
      {news && files === 0 && (
        <main className="welcome">
          <h2>There is no C#, TypeScript, JavaScript or Vue code in this folder</h2>
          <p>{all.join(' ')}</p>
        </main>
      )}
      {asking && !settled && files > 0 && (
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
        {news ? (
          <span>
            {files.toLocaleString()} files, {size.blocks.toLocaleString()} blocks
          </span>
        ) : (
          !problem && <span>Reading…</span>
        )}
        {search && (
          <span className="search">
            {size.wires > 0 ? 'Checking wires' : 'Finding wires'}{' '}
            <progress value={search.done} max={search.of || 1} />
          </span>
        )}
        {news && trusted && !search && (
          <span>{Math.round((100 * news.resolved) / (news.references || 1))}% of references found</span>
        )}
        {files > 0 && !trusted && !asking && !settled && (
          <button type="button" className="quiet" onClick={() => setAsking(true)}>
            Find wires…
          </button>
        )}
        {settled && (untidy > 0 || news?.tidied) && (
          <button
            type="button"
            className="quiet"
            title="Blocks stay where they are while the code changes. Some parts of the map have become hard to read that way, and this arranges them anew."
            onClick={() => attempt(news?.tidied ? undoTidyUp() : tidyUp())}
          >
            {news?.tidied ? 'Undo tidying up' : 'Tidy up'}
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
          {news && trusted && !search && (
            <button
              type="button"
              className="quiet"
              title="The map follows the code by itself. This reads the folder again and looks up all wires, in case something was missed."
              onClick={() => attempt(refresh())}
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
