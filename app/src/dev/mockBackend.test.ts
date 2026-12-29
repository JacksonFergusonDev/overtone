import { describe, expect, it } from "vitest";
import { commands, type AuditProgress } from "../api";
import type { Backend } from "../lib/backend";
import { createMockBackend } from "./mockBackend";

describe("mock backend", () => {
  it("implements every command in api.ts with Backend exhaustiveness", () => {
    const mock: Backend = createMockBackend();
    const apiKeys = Object.keys(commands).sort();
    const mockKeys = Object.keys(mock).sort();
    expect(mockKeys).toEqual(apiKeys);
  });

  it("serves a varied library and applies vibe mutations", async () => {
    const mock = createMockBackend();
    const tracks = await mock.listTracks();
    expect(tracks.length).toBeGreaterThanOrEqual(200);
    expect(
      new Set(tracks.map((t) => t.properties.format)).size,
    ).toBeGreaterThan(2);
    const vibe = await mock.createVibe("Dubs/New");
    await mock.assignVibe([tracks[0].id], vibe.id);
    const after = await mock.listTracks();
    expect(after[0].vibes).toContain(vibe.id);
  });

  it("streams audit progress, rejects a second concurrent audit, and can cancel", async () => {
    const mock = createMockBackend();
    const seen: AuditProgress[] = [];
    const first = mock.auditTracks(null, (p) => seen.push(p));
    await expect(mock.auditTracks(null, () => {})).rejects.toMatchObject({
      code: "busy",
    });
    await mock.cancelAudit();
    const report = await first;
    expect(report.cancelled).toBe(true);
    expect(seen.length).toBeLessThan(40);
  });

  it("supports standalone Check commands and lifecycle", async () => {
    const mock = createMockBackend();
    const phases: string[] = [];
    const report = await mock.checkPaths(
      ["/dj/dub.flac", "/dj/pack.zip", "/dj/archive.rar"],
      (p) => phases.push(p.phase),
    );
    expect(phases).toContain("discovering");
    expect(phases).toContain("analyzing");
    expect(report.analyzed).toBe(2);
    expect(report.failures).toHaveLength(1);
    expect(report.items[1].archive_entry).toBe("Track 01.flac");

    const itemId = report.items[0].id;
    const spec = await mock.checkRenderSpectrogram(itemId, true);
    expect(spec.log_frequency).toBe(true);
    expect(spec.path).toContain("mock://spectrogram/check-");

    const forensics = await mock.checkForensics(itemId);
    expect(forensics.mean_db.length).toBeGreaterThan(0);

    const waveform = await mock.checkWaveform(itemId);
    expect(waveform?.buckets.length).toBeGreaterThan(0);

    const playing = await mock.checkPlay(itemId, true);
    expect(playing.playing).toBe(true);

    await expect(mock.checkRevealFile(itemId)).resolves.toBeUndefined();

    await mock.clearCheck();
    await expect(mock.checkForensics(itemId)).rejects.toMatchObject({
      code: "not_found",
    });
  });

  it("supports DJ Set catalog, folders, analysis, artwork, and playback", async () => {
    const mock = createMockBackend();
    expect((await mock.setCatalog()).folders).toEqual([]);

    await mock.setAddFolder("/dj/Sets/");
    const catalog = await mock.setCatalog();
    expect(catalog.folders).toEqual(["/dj/Sets"]);
    expect(catalog.recordings).toHaveLength(1);

    const recording = catalog.recordings[0];
    expect(await mock.setArtwork(recording.path)).toBeNull();

    const analysis = await mock.setAnalysis(recording.path);
    expect(analysis.duration_sec).toBeGreaterThan(0);
    expect(analysis.waveform.length).toBeGreaterThan(0);

    const playback = await mock.setPlay(recording.path, 42);
    expect(playback.playing).toBe(true);
    expect(playback.position_sec).toBe(42);
    expect(playback.artwork).toBeNull();

    await mock.setRemoveFolder("/dj/Sets");
    const afterRemove = await mock.setCatalog();
    expect(afterRemove.folders).toEqual([]);
    expect(afterRemove.recordings).toEqual([]);
  });
});
