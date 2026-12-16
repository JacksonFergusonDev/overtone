import { create } from "zustand";
import { closeModal, openModal } from "./ui";

export interface ConfirmRequest {
  title: string;
  body: string;
  confirmLabel: string;
  danger?: boolean;
}

export interface Choice {
  value: string;
  label: string;
  primary?: boolean;
}

export interface ChoiceRequest {
  title: string;
  body: string;
  choices: Choice[];
  dismissLabel: string;
}

interface ConfirmState {
  request: ConfirmRequest | null;
  resolve: ((ok: boolean) => void) | null;
  choiceRequest: ChoiceRequest | null;
  resolveChoice: ((value: string | null) => void) | null;
}

export const useConfirm = create<ConfirmState>(() => ({
  request: null,
  resolve: null,
  choiceRequest: null,
  resolveChoice: null,
}));

/** Asks the DJ to confirm in a modal dialog. Resolves false on cancel. */
export function confirmAction(request: ConfirmRequest): Promise<boolean> {
  useConfirm.getState().resolve?.(false);
  return new Promise((resolve) => {
    useConfirm.setState({ request, resolve });
    openModal("confirm");
  });
}

/** Offers several actions in a modal dialog. Resolves the chosen value, or null when dismissed. */
export function chooseAction(request: ChoiceRequest): Promise<string | null> {
  useConfirm.getState().resolveChoice?.(null);
  return new Promise((resolve) => {
    useConfirm.setState({ choiceRequest: request, resolveChoice: resolve });
    openModal("confirm");
  });
}

export function settleChoice(value: string | null): void {
  const { resolveChoice } = useConfirm.getState();
  useConfirm.setState({ choiceRequest: null, resolveChoice: null });
  closeModal();
  resolveChoice?.(value);
}

export function settleConfirm(ok: boolean): void {
  const { resolve } = useConfirm.getState();
  useConfirm.setState({ request: null, resolve: null });
  closeModal();
  resolve?.(ok);
}
