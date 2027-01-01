import { invoke } from "@tauri-apps/api/core";
import type { MediaCommand } from "../bindings/MediaCommand";
import type { OutputDevice } from "../bindings/OutputDevice";
import type { OutputDevices } from "../bindings/OutputDevices";
import type { PlaybackState } from "../bindings/PlaybackState";
import type { TrackId } from "../bindings/TrackId";
import { channel } from "./invoke";

export const playerCommands = {
  /** Native Rust audio playback commands. */
  playerLoad: (trackId: TrackId, autoplay: boolean) =>
    invoke<PlaybackState & { artwork?: string | null }>("player_load", {
      trackId,
      autoplay,
    }),
  playerPlay: () => invoke<PlaybackState>("player_play"),
  playerPause: () => invoke<PlaybackState>("player_pause"),
  playerSeek: (seconds: number) =>
    invoke<PlaybackState>("player_seek", { seconds }),
  playerSetVolume: (volume: number) =>
    invoke<PlaybackState>("player_set_volume", { volume }),
  playerState: () => invoke<PlaybackState>("player_state"),
  /** The connected output devices and the one playback uses. */
  audioOutputDevices: () => invoke<OutputDevices>("audio_output_devices"),
  /** Plays through `device` from now on, or the system default with null. */
  setAudioOutputDevice: (device: OutputDevice | null) =>
    invoke<OutputDevices>("set_audio_output_device", { device }),
  /** Streams commands from media keys, Control Center, and AirPods. */
  mediaSubscribe: (onCommand: (command: MediaCommand) => void) =>
    invoke<void>("media_subscribe", { onCommand: channel(onCommand) }),
};
