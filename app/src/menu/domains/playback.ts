import {
  playPause,
  seekPlaybackBy,
  stepPlayback,
  toggleInspectPlaying,
} from "../../store/actions";
import { musicMapOf, useMusicMaps } from "../../store/musicMaps";
import {
  jumpTo,
  playingSet,
  playingTrackId,
  setVolume,
  toggleMute,
  usePlayer,
} from "../../store/player";
import { clearQueue, useQueue } from "../../store/queue";
import { useQuickDouble } from "../../store/quickDouble";
import { useUi } from "../../store/ui";
import {
  ignorePositionTicks,
  showing,
  type Command,
  type MenuDomain,
} from "./types";

const player = () => usePlayer.getState();
const double = () => useQuickDouble.getState();
const loaded = () => player().source !== null;

function step(direction: 1 | -1): Command {
  const name = direction === 1 ? "Next" : "Previous";
  return {
    run: () => stepPlayback(direction),
    enabled: () =>
      !showing("double") || (double().trackAId !== null && !double().loading),
    title: () =>
      showing("double")
        ? `${name} Deck B Candidate`
        : playingSet(player())
          ? `${name} Chapter`
          : undefined,
  };
}

const seekBy = (seconds: number): Command => ({
  run: () => seekPlaybackBy(seconds),
  enabled: () => (showing("double") ? double().plan !== null : loaded()),
});

const jump = (level: "phrase" | "section", direction: 1 | -1): Command => ({
  run: () => jumpTo(level, direction),
  enabled: () =>
    !showing("double") && musicMapOf(playingTrackId(player())) !== undefined,
});

const VOLUME_STEP = 0.1;

const changeVolume = (delta: number): Command => ({
  run: () => setVolume(Math.round((player().volume + delta) * 100) / 100),
  enabled: () => (delta > 0 ? player().volume < 1 : player().volume > 0),
});

export const playbackDomain: MenuDomain = {
  stores: [
    useUi,
    useQueue,
    useMusicMaps,
    ignorePositionTicks(usePlayer),
    ignorePositionTicks(useQuickDouble),
  ],
  commands: {
    "playback.toggle": {
      run: playPause,
      enabled: () => !showing("double") || double().plan !== null,
      title: () =>
        (showing("double") ? double().playing : player().playing)
          ? "Pause"
          : undefined,
    },
    "playback.next": step(1),
    "playback.previous": step(-1),
    "playback.forward": seekBy(5),
    "playback.back": seekBy(-5),
    "playback.nextPhrase": jump("phrase", 1),
    "playback.previousPhrase": jump("phrase", -1),
    "playback.nextSection": jump("section", 1),
    "playback.previousSection": jump("section", -1),
    "playback.volumeUp": changeVolume(VOLUME_STEP),
    "playback.volumeDown": changeVolume(-VOLUME_STEP),
    "playback.mute": { run: toggleMute, checked: () => player().volume === 0 },
    "playback.inspect": {
      run: toggleInspectPlaying,
      enabled: () =>
        !showing("double") &&
        (playingTrackId(player()) !== null || playingSet(player()) !== null),
      title: () => (playingSet(player()) ? "Open Playing Set" : undefined),
    },
    "playback.clearQueue": {
      run: clearQueue,
      enabled: () => useQueue.getState().entries.length > 0,
    },
  },
};
