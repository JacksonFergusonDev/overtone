import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import App from "../App";
import { TableRectContext } from "../components/TrackTable";
import { closeContextMenu } from "../store/contextMenu";
import { resetDetails } from "../store/details";
import { resetForensics } from "../store/forensics";
import { resetJobs } from "../store/jobs";
import { resetLibrary } from "../store/library";
import { resetPlayer } from "../store/player";
import { resetQuickDouble } from "../store/quickDouble";
import { useToasts } from "../store/toasts";
import { useTrackDrag } from "../store/trackDrag";
import { resetUi } from "../store/ui";
import { resetVisualizer } from "../store/visualizer";
import { resetApple } from "../store/apple";
import { resetMusicMaps } from "../store/musicMaps";
import { useConfirm } from "../store/confirm";

/** A viewport tall enough for every fixture row. */
export const TEST_RECT = { width: 1200, height: 600 };

export function resetStores(): void {
  resetLibrary();
  resetUi();
  resetPlayer();
  resetQuickDouble();
  resetJobs();
  resetDetails();
  resetForensics();
  resetVisualizer();
  resetApple();
  resetMusicMaps();
  useToasts.setState({ toasts: [] });
  useConfirm.setState({ request: null, resolve: null });
  closeContextMenu();
  useTrackDrag.setState({
    ids: null,
    overVibe: null,
    overDoubleNav: null,
    overDoubleDeck: null,
  });
}

/** Renders the whole app against the mocked backend and waits for the library. */
export async function renderApp() {
  const user = userEvent.setup();
  const result = render(
    <TableRectContext.Provider value={TEST_RECT}>
      <App />
    </TableRectContext.Provider>,
  );
  await screen.findByRole("navigation", { name: "Main" });
  return { user, ...result };
}
