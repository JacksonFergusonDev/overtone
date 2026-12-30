import { goTo } from "../../store/actions";
import { MAP_MODELS_SIZE, useApple } from "../../store/apple";
import {
  cancelCheck,
  chooseCheckFiles,
  chooseCheckFolders,
  revealCheckFile,
  useCheck,
} from "../../store/check";
import {
  cancelDuplicates,
  findDuplicates,
  useDuplicates,
} from "../../store/duplicates";
import {
  cancelBackground,
  convertAllWithConfirm,
  runIntegrity,
  runLookup,
  runMusicMap,
  writeTagsWithConfirm,
} from "../../store/jobRunners";
import { cancelAudit, runScan, useJobs } from "../../store/jobs";
import { auditAll, auditPending } from "../../store/libraryTasks";
import { refreshSets, useSets } from "../../store/sets";
import { useUi } from "../../store/ui";
import { idle, showing, type MenuDomain } from "./types";

/** What Cancel Job would stop, or null. */
function cancellable(): (() => Promise<void>) | null {
  const { audit, background } = useJobs.getState();
  const duplicates = useDuplicates.getState();
  if (duplicates.progress) {
    return duplicates.cancelling ? null : cancelDuplicates;
  }
  if (useCheck.getState().running) return cancelCheck;
  if (audit.running) return audit.cancelling ? null : cancelAudit;
  if (background.running) {
    return background.cancelling ? null : cancelBackground;
  }
  return null;
}

export const toolsDomain: MenuDomain = {
  stores: [useUi, useJobs, useCheck, useApple, useDuplicates, useSets],
  commands: {
    "check.files": {
      run: () => {
        goTo("check");
        void chooseCheckFiles();
      },
      enabled: () => !useCheck.getState().running,
    },
    "check.folder": {
      run: () => {
        goTo("check");
        void chooseCheckFolders();
      },
      enabled: () => !useCheck.getState().running,
    },
    "check.reveal": {
      run: () => {
        const { inspectedId } = useCheck.getState();
        if (inspectedId !== null) void revealCheckFile(inspectedId);
      },
      enabled: () =>
        showing("check") && useCheck.getState().inspectedId !== null,
    },

    "library.scan": {
      run: () => void runScan(false),
      enabled: () => !useJobs.getState().scan.running,
    },
    "library.refresh": {
      run: () => void runScan(true),
      enabled: () => !useJobs.getState().scan.running,
    },
    "library.audit": { run: () => void auditPending(), enabled: idle },
    "library.auditAll": { run: () => void auditAll(), enabled: idle },
    "library.map": {
      run: () => void runMusicMap(null),
      enabled: () => idle() && useApple.getState().features !== null,
      title: () => {
        const { features } = useApple.getState();
        return features && features.music_understanding.state !== "ready"
          ? `Map New Tracks (May Download About ${MAP_MODELS_SIZE})`
          : undefined;
      },
    },
    "library.lookup": { run: () => void runLookup(null), enabled: idle },
    "library.integrity": { run: () => void runIntegrity(null), enabled: idle },
    "library.duplicates": {
      run: () => {
        goTo("duplicates");
        void findDuplicates();
      },
      enabled: () => idle() && useDuplicates.getState().progress === null,
    },
    "library.refreshSets": {
      run: () => void refreshSets(),
      enabled: () => (useSets.getState().catalog?.folders.length ?? 0) > 0,
    },
    "library.convert": {
      run: () => void convertAllWithConfirm(),
      enabled: idle,
    },
    "library.writeTags": {
      run: () => void writeTagsWithConfirm(null),
      enabled: idle,
    },
    "library.cancel": {
      run: () => void cancellable()?.(),
      enabled: () => cancellable() !== null,
    },
  },
};
