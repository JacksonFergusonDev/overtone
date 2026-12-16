import { describe, expect, it } from "vitest";
import { pairingLink, parsePairingLink } from "./companion";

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
