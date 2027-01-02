import type { CompanionSetSheets, SheetMix, SheetTrack } from "../lib/types";
import { mockSections } from "./mockBlocks";

function track(
  title: string,
  artist: string,
  facts: [minutes: number, bpm: number, camelot: string, energy: number | null],
  mix: SheetMix | null = null,
): SheetTrack {
  const [minutes, bpm, camelot, energy] = facts;
  return {
    title,
    artist,
    duration_ms: minutes * 60_000,
    bpm,
    camelot,
    energy,
    sections: mockSections(minutes * 60),
    mix,
  };
}

function mix(
  minutes: number,
  nextMinutes: number,
  preset: string,
  more: Partial<SheetMix> = {},
): SheetMix {
  // The drops of `mockSections`.
  return {
    setup: {
      preset,
      point_a: {
        anchor_id: "drop-2",
        label: "Drop 2",
        position_sec: minutes * 60 * 0.66,
      },
      point_b: {
        anchor_id: "drop-1",
        label: "Drop 1",
        position_sec: nextMinutes * 60 * 0.21,
      },
    },
    notes: "",
    practiced: true,
    ...more,
  };
}

/** What a phone keeps from a computer with two planned sets. */
export function mockSetSheets(host_name: string): CompanionSetSheets {
  return {
    host_id: "mock-host-1",
    host_name,
    synced_at: Date.now(),
    sheets: [
      {
        id: 1,
        name: "Friday warehouse",
        notes: "Second slot, 23:00. Doors are late, so start calm.",
        blocks: [
          {
            name: "Opening",
            notes: "",
            tracks: [
              track("Low Tide", "Marrow", [5, 172, "8A", 2]),
              track(
                "Glasshouse",
                "Ives & Oda",
                [4.5, 172, "8A", 3],
                mix(4.5, 4, "breakdown_blend", {
                  notes: "Swap the bass on the last 8 bars.",
                }),
              ),
            ],
          },
          {
            name: "Double drops",
            notes: "Keep it moving, no long blends.",
            tracks: [
              track(
                "Redline",
                "Kestrel",
                [4, 174, "9A", 5],
                mix(4, 4, "double_drop"),
              ),
              track(
                "Anvil (Night Shift Remix of the Original Extended Mix)",
                "Kestrel, Torrent & The Long Name Collective",
                [4, 174, "9A", 5],
                mix(4, 5, "double_drop", { practiced: false }),
              ),
              track("Undertow", "Halden", [5, 174, "3B", null]),
            ],
          },
          {
            name: "Comedown",
            notes: "",
            tracks: [
              { ...track("Ferns", "Ives", [6, 140, "3B", 2]), sections: [] },
            ],
          },
        ],
      },
      {
        id: 2,
        name: "Radio hour",
        notes: "",
        blocks: [
          {
            name: "Warm up",
            notes: "",
            tracks: [track("Low Tide", "Marrow", [5, 172, "8A", 2])],
          },
        ],
      },
    ],
  };
}
