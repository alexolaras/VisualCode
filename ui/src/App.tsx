import { useEffect, useState } from 'react';
import type { Launch } from './generated/Launch';
import { chooseFolder, launch } from './host';
import { MapPage } from './MapPage';

export function App() {
  const [started, setStarted] = useState<Launch>();
  const [folder, setFolder] = useState<string>();

  useEffect(() => {
    launch().then((started) => {
      setStarted(started);
      setFolder((folder) => folder ?? started.folder ?? undefined);
    });
  }, []);

  const choose = async () => {
    const chosen = await chooseFolder();
    if (chosen !== null) {
      setFolder(chosen);
    }
  };

  if (!started) {
    return null;
  }
  if (folder === undefined) {
    return (
      <main className="welcome">
        <h1>VisualCode</h1>
        <p>A map of your code. It shows C#, TypeScript, JavaScript and Vue so far.</p>
        <button type="button" onClick={choose}>
          Open a folder
        </button>
      </main>
    );
  }
  // The key makes a new page for each folder, with nothing left over from the last one.
  return <MapPage key={folder} folder={folder} onChoose={choose} checkFrames={started.checkFrames} />;
}
