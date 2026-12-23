import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";
import { backend } from "../test/backendMock";
import { SetWebLink } from "./SetWebLink";

vi.mock("../lib/backend", () => import("../test/backendMock"));

it("passes the decoded SoundCloud search and preserves it in the web fallback", async () => {
  const search = vi.fn<(term: string) => boolean>();
  search.mockReturnValueOnce(true).mockReturnValueOnce(false);
  const previous = window.OvertoneAndroid;
  window.OvertoneAndroid = { openSoundCloudSearch: search };
  const href =
    "https://soundcloud.com/search/sounds?q=D%C3%A9j%C3%A0%20Vu%20%26%20DJ%20Mix";
  try {
    render(
      <SetWebLink href={href} preferApp>
        SoundCloud
      </SetWebLink>,
    );
    const user = userEvent.setup();
    const link = screen.getByRole("link", { name: "SoundCloud" });
    await user.click(link);
    expect(search).toHaveBeenLastCalledWith("Déjà Vu & DJ Mix");
    expect(backend.setOpenLink).not.toHaveBeenCalled();
    await user.click(link);
    expect(backend.setOpenLink).toHaveBeenCalledWith(href, true);
  } finally {
    window.OvertoneAndroid = previous;
  }
});
