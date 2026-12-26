import { resetApple } from "../store/apple";
import { useConfirm } from "../store/confirm";
import { closeContextMenu } from "../store/contextMenu";
import { resetDetails } from "../store/details";
import { resetForensics } from "../store/forensics";
import { resetHistory } from "../store/history";
import { resetJobs } from "../store/jobs";
import { resetLibrary } from "../store/library";
import { resetMusicMaps } from "../store/musicMaps";
import { resetPlayer } from "../store/player";
import { resetQueue } from "../store/queue";
import { resetQuickDouble } from "../store/quickDouble";
import { resetSyncRecovery } from "../store/syncRecovery";
import { resetToasts } from "../store/toasts";
import { useTrackDrag } from "../store/trackDrag";
import { resetUi } from "../store/ui";
import { resetVisualizer } from "../store/visualizer";

export function resetStores(): void {
  resetLibrary();
  resetUi();
  resetPlayer();
  resetQueue();
  resetQuickDouble();
  resetHistory();
  resetJobs();
  resetDetails();
  resetForensics();
  resetVisualizer();
  resetApple();
  resetMusicMaps();
  resetSyncRecovery();
  resetToasts();
  useConfirm.setState({ request: null, resolve: null });
  closeContextMenu();
  useTrackDrag.setState({
    ids: null,
    overVibe: null,
    overDoubleNav: null,
    overDoubleDeck: null,
  });
}
