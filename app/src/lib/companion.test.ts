import { describe, expect, it } from "vitest";
import { describeEdit, pairingLink, parsePairingLink } from "./companion";

describe("pairing links", () => {
  it("carries the Mac, the code, and every address", () => {
    const text = pairingLink({
      host_id: "mac-1",
      code: "012345",
      urls: ["http://192.168.1.42:4242", "http://100.101.102.103:4242"],
    });
    expect(parsePairingLink(text)).toEqual({
      hostId: "mac-1",
      code: "012345",
      urls: ["192.168.1.42:4242", "100.101.102.103:4242"],
    });
  });

  it("reads the link the home server prints", () => {
    // The same text `PairingPayload::to_link` is tested against in
    // crates/companion/src/protocol.rs.
    const fromServer =
      "overtone://pair?host=3f9c2a1e-7b44-4d0e-9a51-0c2e6d7a8b19&code=654321&url=10.0.0.5:4242&url=https://pi.tail1234.ts.net";
    expect(parsePairingLink(fromServer)).toEqual({
      hostId: "3f9c2a1e-7b44-4d0e-9a51-0c2e6d7a8b19",
      code: "654321",
      urls: ["10.0.0.5:4242", "https://pi.tail1234.ts.net"],
    });
  });

  it.each([
    "https://example.com",
    "overtone://pair?code=123456&url=192.168.1.42:4242",
    "overtone://pair?host=mac-1&url=192.168.1.42:4242",
    "overtone://pair?host=mac-1&code=123456",
    "",
  ])("rejects %j", (text) => {
    expect(parsePairingLink(text)).toBeNull();
  });
});

describe("describeEdit", () => {
  it("says what the edit was", () => {
    expect(
      describeEdit(
        "vibe_unassign",
        '{"kind":"vibe_unassign","vibe_slug":"dubs"}',
      ),
    ).toBe("Remove a track from dubs");
    expect(
      describeEdit(
        "set_field_override",
        '{"kind":"set_field_override","field":"title"}',
      ),
    ).toBe("Set a track's title");
    expect(describeEdit("set_review", "{}")).toBe("Change a track's review");
  });

  it("copes with an edit it cannot read", () => {
    expect(describeEdit("vibe_assign", "not json")).toBe(
      "Add a track to a Vibe",
    );
    expect(describeEdit("something_new", "{}")).toBe("An edit");
  });
});
