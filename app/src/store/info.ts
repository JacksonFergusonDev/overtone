import { create } from "zustand";
import type { InfoTopic } from "../lib/explanations";

/** Where the (i) button that opened the explanation sits on screen. */
export interface InfoAnchor {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

interface InfoState {
  topic: InfoTopic | null;
  anchor: InfoAnchor | null;
}

export const useInfo = create<InfoState>(() => ({ topic: null, anchor: null }));

/** The button that opened the explanation, to give focus back to. */
let opener: HTMLElement | null = null;

/** Opens the explanation of `topic` beside `button`, or closes it if open. */
export function toggleInfo(topic: InfoTopic, button: HTMLElement): void {
  if (useInfo.getState().topic === topic) {
    closeInfo();
    return;
  }
  const rect = button.getBoundingClientRect();
  opener = button;
  useInfo.setState({
    topic,
    anchor: {
      left: rect.left,
      top: rect.top,
      right: rect.right,
      bottom: rect.bottom,
    },
  });
}

export function closeInfo(): void {
  if (useInfo.getState().topic === null) return;
  useInfo.setState({ topic: null, anchor: null });
  const button = opener;
  opener = null;
  if (button?.isConnected) button.focus();
}
