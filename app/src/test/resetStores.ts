import { resetApple } from "../store/apple";
import { resetBlocks } from "../store/blocks";
import { resetEnergy } from "../store/energy";
import { useConfirm } from "../store/confirm";
import { closeContextMenu } from "../store/contextMenu";
import { resetDetails } from "../store/details";
import { resetDrafts } from "../store/drafts";
import { resetDuplicates } from "../store/duplicates";
import { resetForensics } from "../store/forensics";
import { resetHistory } from "../store/history";
import { resetJobs } from "../store/jobs";
import { resetLibrary } from "../store/library";
import { resetRoots } from "../store/libraryTasks";
import { resetMusicMaps } from "../store/musicMaps";
import { resetPlayer } from "../store/player";
import { resetQueue } from "../store/queue";
import { resetQuickDouble } from "../store/quickDouble";
import { resetSyncPlans } from "../store/syncPlans";
import { resetSyncRecovery } from "../store/syncRecovery";
import { resetSyncStatus } from "../store/syncStatus";
import { resetSetSheets } from "../store/setSheets";
import { resetToasts } from "../store/toasts";
import { useTrackDrag } from "../store/trackDrag";
import { resetUi } from "../store/ui";
import { resetVibeEditor } from "../store/vibeEditor";
import { resetVisualizer } from "../store/visualizer";

export function resetStores(): void {
  resetLibrary();
  resetUi();
  resetPlayer();
  resetQueue();
  resetQuickDouble();
  resetBlocks();
  resetEnergy();
  resetSetSheets();
  resetHistory();
  resetJobs();
  resetDetails();
  resetDrafts();
  resetForensics();
  resetVisualizer();
  resetApple();
  resetMusicMaps();
  resetSyncRecovery();
  resetSyncStatus();
  resetSyncPlans();
  resetDuplicates();
  resetRoots();
  resetVibeEditor();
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
