import { goTo } from "../../store/actions";
import { useJobs } from "../../store/jobs";
import {
  COMMENT_TAGS,
  REKORDBOX_TAGS,
  REKORDBOX_XML,
  restoreCommentsWithConfirm,
  SERATO,
  TRAKTOR,
} from "../../store/syncPlans";
import { useSyncRecovery } from "../../store/syncRecovery";
import { refreshSyncStatus } from "../../store/syncStatus";
import { useUi } from "../../store/ui";
import { idle, showing, type Command, type MenuDomain } from "./types";

/** Opens Sync at one of its sections. */
function openSync(headingId?: string): void {
  // Opening the view reads everything again, so don't ask twice.
  if (showing("sync")) refreshSyncStatus();
  else goTo("sync");
  if (!headingId) return;
  // The first visit mounts the view, so wait until it is there.
  requestAnimationFrame(() =>
    document
      .getElementById(headingId)
      ?.closest("section")
      ?.scrollIntoView({ block: "start" }),
  );
}

/** Only previews: applying is a step of its own, in the Sync view. */
function previewSync(
  target: {
    use: { getState: () => { busy: unknown } };
    preview: () => Promise<void>;
  },
  headingId: string,
): Command {
  return {
    run: () => {
      openSync(headingId);
      void target.preview();
    },
    enabled: () => target.use.getState().busy === null,
  };
}

export const syncDomain: MenuDomain = {
  stores: [
    useUi,
    useJobs,
    useSyncRecovery,
    SERATO.use,
    REKORDBOX_XML.use,
    REKORDBOX_TAGS.use,
    TRAKTOR.use,
    COMMENT_TAGS.use,
  ],
  commands: {
    "sync.serato": previewSync(SERATO, "sync-serato"),
    "sync.rekordbox": previewSync(REKORDBOX_XML, "sync-rekordbox"),
    "sync.rekordboxTags": previewSync(REKORDBOX_TAGS, "sync-rekordbox-my-tags"),
    "sync.traktor": previewSync(TRAKTOR, "sync-traktor"),
    "sync.comments": previewSync(COMMENT_TAGS, "sync-comment-tags"),
    "sync.usb": { run: () => openSync("sync-usb-stick") },
    "sync.recover": {
      run: () => openSync(),
      enabled: () => useSyncRecovery.getState().interrupted.length > 0,
    },
    "sync.restore": { run: () => openSync("sync-history") },
    "sync.restoreComments": {
      run: () => {
        openSync("sync-comment-tags");
        void restoreCommentsWithConfirm();
      },
      enabled: () => idle() && COMMENT_TAGS.use.getState().busy === null,
    },
  },
};
