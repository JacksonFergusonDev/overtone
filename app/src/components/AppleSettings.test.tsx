import { render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import * as platform from "../lib/platform";
import { useApple } from "../store/apple";
import { MusicMapCard } from "./AppleSettings";

vi.mock("../lib/backend", () => import("../test/backendMock"));

afterEach(() => {
  useApple.setState({ features: null });
  vi.restoreAllMocks();
});

function withoutMusicUnderstanding() {
  useApple.setState({
    features: {
      music_understanding: { state: "unsupported", message: null },
      foundation_models: { state: "unsupported", message: null },
    },
  });
}

describe("MusicMapCard", () => {
  it("tells a phone that its paired Mac's maps are used", () => {
    vi.spyOn(platform, "isAndroid").mockReturnValue(true);
    withoutMusicUnderstanding();
    render(<MusicMapCard />);
    expect(
      screen.getByText(/less accurate than Music Understanding/),
    ).toHaveTextContent("Tracks from a paired Mac use the Mac's maps");
  });

  it("doesn't mention a paired Mac on a Mac", () => {
    vi.spyOn(platform, "isAndroid").mockReturnValue(false);
    withoutMusicUnderstanding();
    render(<MusicMapCard />);
    expect(
      screen.getByText(/less accurate than Music Understanding/),
    ).not.toHaveTextContent("paired Mac");
  });
});
