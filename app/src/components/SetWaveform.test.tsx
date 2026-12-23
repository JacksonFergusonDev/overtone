import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { SetWaveform } from "./SetWaveform";

it("moves the zoomed waveform with the drag and commits the centered time on release", () => {
  const onSeek = vi.fn();
  render(
    <SetWaveform
      buckets={[]}
      chapters={[]}
      position={120}
      duration={3600}
      zoomSpan={60}
      followPlayback={false}
      onSeek={onSeek}
    />,
  );
  const slider = screen.getByRole("slider", { name: "Seek in set" });
  const waveform = slider.parentElement!;
  vi.spyOn(waveform, "getBoundingClientRect").mockReturnValue(
    new DOMRect(0, 0, 300, 64),
  );
  const pointer = (type: string, x: number) => {
    const event = new MouseEvent(type, { bubbles: true, clientX: x });
    Object.defineProperty(event, "pointerId", { value: 1 });
    fireEvent(waveform, event);
  };

  pointer("pointerdown", 150);
  pointer("pointermove", 100);
  expect(slider).toHaveValue("130");
  expect(onSeek).not.toHaveBeenCalled();
  pointer("pointerup", 100);
  expect(onSeek).toHaveBeenLastCalledWith(130);

  pointer("pointerdown", 150);
  pointer("pointermove", 200);
  expect(slider).toHaveValue("110");
  pointer("pointercancel", 200);
  expect(slider).toHaveValue("120");
  expect(onSeek).toHaveBeenCalledTimes(1);

  pointer("pointerdown", 225);
  pointer("pointerup", 225);
  expect(onSeek).toHaveBeenLastCalledWith(135);
});
