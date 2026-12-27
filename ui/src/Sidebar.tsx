import { Fragment, type KeyboardEvent, useEffect, useRef, useState } from 'react';
import type { Details } from './generated/Details';
import type { Listed } from './generated/Listed';
import type { Listing } from './generated/Listing';
import type { Position } from './generated/Position';
import type { Related } from './generated/Related';
import { findBlocks, lookAt } from './host';

/** Long lists begin with this many entries, so that both of them fit on the screen. */
const FIRST = 6;

interface Props {
  /** The id of the selected block. */
  selected: number | undefined;
  /** Another number for every map that was shown, from 1. The same id can be another block there. */
  version: number;
  /** Says why some wires may be missing. */
  note: string | undefined;
  onGo: (id: number) => void;
  /** Shows the code of a block. */
  onRead: (id: number) => void;
  /** Opens a place in an editor: in the one with this name, or in the first one that a block has. */
  onOpen: (position: Position, editor?: string) => void;
  onProblem: (error: unknown) => void;
}

/** Finds blocks by name, and tells what uses the selected one. */
export function Sidebar({ selected, version, note, onGo, onRead, onOpen, onProblem }: Props) {
  const input = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState('');
  const [searching, setSearching] = useState(false);
  const [found, setFound] = useState<Listing<Listed>>();
  /** The position of the result that the Enter key goes to. */
  const [active, setActive] = useState(0);
  const [details, setDetails] = useState<(Details & { id: number }) | null>(null);

  // biome-ignore lint/correctness/useExhaustiveDependencies: a new map has other answers
  useEffect(() => {
    let wanted = query.trim() !== '';
    if (wanted) {
      findBlocks(query).then((found) => wanted && setFound(found), onProblem);
    } else {
      setFound(undefined);
    }
    return () => {
      wanted = false;
    };
  }, [query, version, onProblem]);

  // biome-ignore lint/correctness/useExhaustiveDependencies: a new map has other answers
  useEffect(() => {
    let wanted = selected !== undefined;
    if (selected !== undefined) {
      const show = (details: Details | null) => setDetails(details && { ...details, id: selected });
      lookAt(selected).then((details) => wanted && show(details), onProblem);
    } else {
      setDetails(null);
    }
    return () => {
      wanted = false;
    };
  }, [selected, version, onProblem]);

  useEffect(() => {
    const focus = (event: globalThis.KeyboardEvent) => {
      if ((event.ctrlKey || event.metaKey) && ['f', 'p'].includes(event.key.toLowerCase())) {
        event.preventDefault();
        input.current?.focus();
        input.current?.select();
      }
    };
    window.addEventListener('keydown', focus);
    return () => window.removeEventListener('keydown', focus);
  }, []);

  const go = (id: number) => {
    input.current?.blur();
    onGo(id);
  };
  const press = (event: KeyboardEvent) => {
    const last = (found?.items.length ?? 0) - 1;
    if (event.key === 'ArrowDown') {
      setActive(Math.min(last, active + 1));
    } else if (event.key === 'ArrowUp') {
      setActive(Math.max(0, active - 1));
    } else if (event.key === 'Enter') {
      // Whoever types fast may not have seen the answer yet.
      findBlocks(query).then(({ items }) => items[active] && go(items[active].id), onProblem);
    } else if (event.key === 'Escape') {
      setQuery('');
      input.current?.blur();
    } else {
      return;
    }
    event.preventDefault();
  };

  const listed = searching ? found : undefined;
  const position = details?.positions[0];
  const [editor, ...others] = details?.editors ?? [];
  const openIn = (other: string) => {
    if (details && position) {
      onOpen(position, other);
      // From now on, it is the first one for this language.
      setDetails({ ...details, editors: [other, ...details.editors.filter((each) => each !== other)] });
    }
  };
  useEffect(() => {
    const open = (event: globalThis.KeyboardEvent) => {
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'e') {
        event.preventDefault();
        if (position && !listed && !event.repeat) {
          onOpen(position);
        }
      }
    };
    window.addEventListener('keydown', open);
    return () => window.removeEventListener('keydown', open);
  }, [position, listed, onOpen]);

  // As long as wires are missing, having none means nothing.
  const isUnknown = note !== undefined && details?.usedBy.total === 0 && details.uses.total === 0;
  return (
    <aside className="sidebar">
      <input
        ref={input}
        type="search"
        role="combobox"
        aria-label="Find a block by its name"
        aria-expanded={listed !== undefined}
        aria-controls="found"
        aria-activedescendant={listed?.items[active] && `found-${active}`}
        placeholder="Find a class, function, file…"
        title="Ctrl+F"
        disabled={version === 0}
        spellCheck={false}
        value={query}
        onChange={(event) => {
          setQuery(event.target.value);
          setActive(0);
        }}
        onKeyDown={press}
        onFocus={() => setSearching(true)}
        onBlur={() => setSearching(false)}
      />
      {listed && (
        // Pressing the mouse here must not take the focus from the text field, or this would be gone.
        <div className="scrolling" onPointerDown={(event) => event.preventDefault()}>
          <div id="found" role="listbox" aria-label="Blocks">
            {listed.items.map((block, index) => (
              <div
                key={block.id}
                id={`found-${index}`}
                role="option"
                tabIndex={-1}
                aria-selected={index === active}
                className="row"
                ref={index === active ? scrollTo : undefined}
                onClick={() => go(block.id)}
                onKeyDown={press}
              >
                <Title block={block} />
              </div>
            ))}
          </div>
          {listed.total === 0 ? (
            <p className="quiet">Nothing on the map is called like that.</p>
          ) : (
            <Rest of={listed} />
          )}
        </div>
      )}
      {!listed && details && (
        // The key makes new lists for each block, with their first entries only.
        <div key={details.id} className="scrolling">
          <nav aria-label="Containers">
            {details.around.map(({ id, name }) => (
              <button key={id} type="button" className="link" onClick={() => onGo(id)}>
                {name}
              </button>
            ))}
          </nav>
          <h2>{details.name}</h2>
          {details.signature && <code>{details.signature}</code>}
          <p>
            {details.kind}, {details.lines.toLocaleString()} {details.lines === 1 ? 'line' : 'lines'}
          </p>
          {position && (
            <>
              <ul className="positions">
                {details.positions.map((position) => (
                  <li key={position.file}>
                    <button
                      type="button"
                      className="link"
                      disabled={!editor}
                      title={editor && `Opens it in ${editor}`}
                      onClick={() => onOpen(position)}
                    >
                      {position.file}
                      {details.kind !== 'file' && `:${position.line}`}
                    </button>
                  </li>
                ))}
              </ul>
              <div className="actions">
                <button
                  type="button"
                  className="quiet"
                  title="Shows it on the map. The Esc key ends that"
                  onClick={() => onRead(details.id)}
                >
                  Read the code
                </button>
                {editor && (
                  <button type="button" className="quiet" title="Ctrl+E" onClick={() => onOpen(position)}>
                    Open in {editor}
                  </button>
                )}
              </div>
              {others.length > 0 && (
                <p className="others">
                  or in{' '}
                  {others.map((other, index) => (
                    <Fragment key={other}>
                      {index > 0 && ', '}
                      <button type="button" className="link" onClick={() => openIn(other)}>
                        {other}
                      </button>
                    </Fragment>
                  ))}
                </p>
              )}
            </>
          )}
          {note && <p className="note">{note}</p>}
          {!isUnknown && (
            <>
              <Relations title="Used by" className="in" arrow="→" of={details.usedBy} onGo={onGo} />
              {details.through.total > 0 ? (
                <>
                  <Relations
                    title="May be used by"
                    className="in"
                    arrow="→"
                    of={details.through}
                    onGo={onGo}
                  />
                  <p className="quiet">
                    They use an interface or a base class, and this is one of the implementations behind it.
                  </p>
                </>
              ) : (
                details.usedBy.total === 0 && (
                  <p className="quiet">
                    It can still be in use. A framework may call it, and some names are only looked up while
                    the program runs.
                  </p>
                )
              )}
              {details.behind.total > 0 && (
                <Relations
                  title={details.behindTitle}
                  className="in"
                  arrow="→"
                  of={details.behind}
                  onGo={onGo}
                />
              )}
              <Relations title="Uses" className="out" arrow="←" of={details.uses} onGo={onGo} />
            </>
          )}
        </div>
      )}
      {!listed && !details && (
        <p className="quiet">Select a block on the map to see what uses it and what it uses.</p>
      )}
    </aside>
  );
}

interface RelationsProps {
  title: string;
  /** Gives the title the color of these wires on the map. */
  className: string;
  /** Points from the outside to the selected block, or the other way. */
  arrow: string;
  of: Listing<Related>;
  onGo: (id: number) => void;
}

function Relations({ title, className, arrow, of, onGo }: RelationsProps) {
  const [opened, setOpened] = useState(false);
  // A button for a single entry would take as much room as that entry.
  const all = opened || of.total <= FIRST + 1;
  return (
    <section>
      <h3 className={className}>
        {title} {of.total.toLocaleString()}
      </h3>
      <ul>
        {of.items.slice(0, all ? of.total : FIRST).map(({ block, how, ends }) => (
          <li key={block.id}>
            <button type="button" className="row" onClick={() => onGo(block.id)}>
              <Title block={block} />
              <span className="how">
                {how}
                {ends.total > 0 && ` ${arrow} ${ends.items.join(', ')}`}
                {ends.total > ends.items.length && ` and ${ends.total - ends.items.length} more`}
              </span>
            </button>
          </li>
        ))}
      </ul>
      {all ? (
        <Rest of={of} />
      ) : (
        <button type="button" className="quiet more" onClick={() => setOpened(true)}>
          Show more
        </button>
      )}
    </section>
  );
}

function Title({ block: { name, kind, around } }: { block: Listed }) {
  return (
    <>
      <span className="name">{name}</span> <span className="quiet">{kind}</span>
      <span className="around quiet" title={around.join(' › ')}>
        {around.slice(-2).join(' › ')}
      </span>
    </>
  );
}

/** Says how many entries a list has left out. */
function Rest({ of: { items, total } }: { of: Listing<unknown> }) {
  return total > items.length && <p className="quiet">and {(total - items.length).toLocaleString()} more</p>;
}

const scrollTo = (element: HTMLElement | null) => element?.scrollIntoView({ block: 'nearest' });
