import {
  Download,
  Pin,
  RefreshCw,
  Smartphone,
  Unlink,
  Wifi,
} from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { backend, errorMessage } from "../lib/backend";
import { formatDateTime } from "../lib/format";
import { isAndroid } from "../lib/platform";
import { vibeSlug } from "../lib/vibes";
import type {
  CompanionAudioQuality,
  CompanionClientStatus,
  CompanionHostSummary,
  CompanionServerStatus,
  PairingPayload,
  SyncSummary,
} from "../lib/types";
import { confirmAction } from "../store/confirm";
import { reloadTracks, useLibrary } from "../store/library";
import { notify, notifyError } from "../store/toasts";
import { useUi } from "../store/ui";

const QUALITY_OPTIONS: { value: CompanionAudioQuality; label: string }[] = [
  { value: "original", label: "Original (lossless / source)" },
  { value: "aac256", label: "Compact AAC 256 kbps" },
  { value: "aac192", label: "Compact AAC 192 kbps" },
];

const CACHE_LIMIT_OPTIONS = [1024, 2048, 4096, 8192];

const DEFAULT_PHONE_NAME = "Android Phone";

function plural(count: number, noun: string): string {
  return `${count} ${noun}${count === 1 ? "" : "s"}`;
}

/** Shows what a sync changed. Waveforms may have been recomputed. */
async function reloadAfterSync(): Promise<void> {
  useLibrary.setState({ waveforms: new Map() });
  await reloadTracks();
}

function syncMessage({
  import: imported,
  ops_pushed,
  ops_skipped,
}: SyncSummary) {
  const parts = [
    imported.unchanged
      ? "Already up to date"
      : `Synced ${plural(imported.tracks_imported, "track")}`,
  ];
  if (ops_pushed > 0) parts.push(`sent ${plural(ops_pushed, "edit")}`);
  const message = `${parts.join(" and ")}.`;
  return ops_skipped > 0
    ? `${message} ${plural(ops_skipped, "edit")} didn't apply because your Mac had a newer one or no longer has the item.`
    : message;
}

function formatMb(bytes: number): string {
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function DesktopCompanionCard() {
  const visible = useUi((s) => s.view === "settings");
  const [status, setStatus] = useState<CompanionServerStatus | null>(null);
  const [pairing, setPairing] = useState<PairingPayload | null>(null);
  const [busy, setBusy] = useState(false);

  const refresh = useCallback(() => {
    backend
      .companionServerStatus()
      .then(setStatus, (error: unknown) =>
        notifyError(`Couldn't load companion status: ${errorMessage(error)}`),
      );
  }, []);

  useEffect(() => {
    if (visible) refresh();
  }, [visible, refresh]);

  const toggleServer = async () => {
    if (!status) return;
    setBusy(true);
    try {
      const next = status.running
        ? await backend.companionStopServer()
        : await backend.companionStartServer();
      setStatus(next);
      if (!next.running) setPairing(null);
      notify(
        next.running
          ? "Companion host is listening on your network."
          : "Companion host stopped.",
      );
    } catch (error) {
      notifyError(`Companion server error: ${errorMessage(error)}`);
    } finally {
      setBusy(false);
    }
  };

  const generateCode = async () => {
    setBusy(true);
    try {
      const payload = await backend.companionCreatePairing();
      setPairing(payload);
      refresh();
    } catch (error) {
      notifyError(`Couldn't create pairing code: ${errorMessage(error)}`);
    } finally {
      setBusy(false);
    }
  };

  const revoke = async (deviceId: string, name: string) => {
    try {
      await backend.companionRevokeDevice(deviceId);
      notify(`Revoked ${name}.`);
      refresh();
    } catch (error) {
      notifyError(`Couldn't revoke device: ${errorMessage(error)}`);
    }
  };

  const activeDevices = (status?.devices ?? []).filter(
    (d) => d.revoked_at === null,
  );

  return (
    <section className="card" aria-labelledby="settings-companion">
      <header className="card-header">
        <div>
          <h2 id="settings-companion">Mobile companion</h2>
        </div>
        <div className="card-actions">
          <button
            type="button"
            className="btn"
            disabled={busy || !status}
            onClick={() => void toggleServer()}
          >
            <Wifi size={14} aria-hidden="true" />
            {status?.running ? "Stop host" : "Start host"}
          </button>
          <button
            type="button"
            className="btn btn-primary"
            disabled={busy}
            onClick={() => void generateCode()}
          >
            <Smartphone size={14} aria-hidden="true" />
            Pair a phone
          </button>
        </div>
      </header>

      <p className="dim">
        Stream your library to Overtone on Android, pin Vibes offline, and sync
        back mobile Vibe tags, review verdicts, and metadata edits over Wi-Fi or
        Tailscale. Once started, the host starts with Overtone until you stop
        it.
      </p>

      {status && (
        <dl className="facts">
          <div>
            <dt>Status</dt>
            <dd>{status.running ? "Listening" : "Stopped"}</dd>
          </div>
          {status.running && status.urls.length > 0 && (
            <div>
              <dt>Address</dt>
              <dd className="mono">{status.urls.join(", ")}</dd>
            </div>
          )}
          <div>
            <dt>AAC transcode</dt>
            <dd>
              {status.transcode_available
                ? "Available (ffmpeg)"
                : "Unavailable (original files only)"}
            </dd>
          </div>
        </dl>
      )}

      {pairing && (
        <div className="companion-pairing" role="status">
          <p className="dim">
            Enter this address and 6-digit code in Overtone on Android. The code
            works once, for 5 minutes, and stops after 5 wrong guesses.
            {pairing.urls.length > 1 &&
              " Use the second address (Tailscale) when the phone is away from your Wi-Fi."}
          </p>
          <div className="companion-code-row">
            <span className="companion-code mono">{pairing.code}</span>
            <span className="companion-addresses mono">
              {pairing.urls.map((url) => (
                <span key={url}>{url}</span>
              ))}
            </span>
          </div>
        </div>
      )}

      {activeDevices.length > 0 && (
        <ul className="root-list" aria-label="Paired phones">
          {activeDevices.map((device) => (
            <li key={device.device_id}>
              <div>
                <strong>{device.name}</strong>
                {device.last_seen_at !== null && (
                  <span className="dim">
                    {" "}
                    · last seen {formatDateTime(device.last_seen_at)}
                  </span>
                )}
              </div>
              <button
                type="button"
                className="btn"
                onClick={() => void revoke(device.device_id, device.name)}
              >
                <Unlink size={14} aria-hidden="true" />
                Revoke
              </button>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

function MobileHostPanel({
  summary,
  onChanged,
}: {
  summary: CompanionHostSummary;
  onChanged: () => void;
}) {
  const vibes = useLibrary((s) => s.vibes);
  const [busy, setBusy] = useState(false);
  const [reconnecting, setReconnecting] = useState(false);
  const { host } = summary;
  const pinnedSet = new Set(summary.pinned_vibes);

  const syncNow = async () => {
    setBusy(true);
    try {
      const result = await backend.companionSync(host.host_id);
      await reloadAfterSync();
      onChanged();
      notify(syncMessage(result));
    } catch (error) {
      notifyError(`Sync failed: ${errorMessage(error)}`);
    } finally {
      setBusy(false);
    }
  };

  const downloadPinned = async () => {
    setBusy(true);
    try {
      const result = await backend.companionDownloadPinned(host.host_id);
      onChanged();
      if (result.failed > 0) {
        notifyError(
          `Downloaded ${plural(result.downloaded, "offline track")}, but ${result.failed} failed: ${result.error ?? "unknown error"}`,
        );
      } else {
        notify(
          result.downloaded > 0
            ? `Downloaded ${plural(result.downloaded, "offline track")} (${formatMb(result.cache_bytes)} cached).`
            : "Every pinned track is already on this phone.",
        );
      }
    } catch (error) {
      notifyError(`Offline download failed: ${errorMessage(error)}`);
    } finally {
      setBusy(false);
    }
  };

  const updatePrefs = async (
    audioQuality: CompanionAudioQuality,
    cacheLimitMb: number,
  ) => {
    try {
      await backend.companionSetPrefs(host.host_id, audioQuality, cacheLimitMb);
      onChanged();
    } catch (error) {
      notifyError(`Couldn't save companion settings: ${errorMessage(error)}`);
    }
  };

  const togglePin = async (slug: string, pinned: boolean) => {
    try {
      await backend.companionPinVibe(host.host_id, slug, pinned);
      onChanged();
    } catch (error) {
      notifyError(`Couldn't update offline pin: ${errorMessage(error)}`);
    }
  };

  const reconnect = async (address: string, code: string) => {
    setBusy(true);
    try {
      if (code) {
        const result = await backend.companionPair(
          address,
          code,
          DEFAULT_PHONE_NAME,
        );
        await reloadAfterSync();
        notify(syncMessage(result));
      } else {
        await backend.companionSetAddress(host.host_id, address);
        notify(`Reconnected to ${host.name}.`);
      }
      setReconnecting(false);
      onChanged();
    } catch (error) {
      notifyError(`Couldn't reconnect: ${errorMessage(error)}`);
    } finally {
      setBusy(false);
    }
  };

  const unpair = async () => {
    const unsent =
      summary.pending_ops > 0
        ? ` ${plural(summary.pending_ops, "edit")} you haven't synced will be lost.`
        : "";
    const ok = await confirmAction({
      title: `Unpair ${host.name}?`,
      body: `This removes its tracks, downloaded audio, and offline pins from this phone.${unsent} If only the address changed, use Reconnect instead.`,
      confirmLabel: "Unpair",
      danger: true,
    });
    if (!ok) return;
    setBusy(true);
    try {
      await backend.companionUnpair(host.host_id);
      await reloadTracks();
      onChanged();
      notify(`Unpaired ${host.name}.`);
    } catch (error) {
      notifyError(`Couldn't unpair host: ${errorMessage(error)}`);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="companion-host">
      <dl className="facts">
        <div>
          <dt>Desktop</dt>
          <dd>{host.name}</dd>
        </div>
        <div>
          <dt>Address</dt>
          <dd className="mono">{host.base_url}</dd>
        </div>
        <div>
          <dt>Last synced</dt>
          <dd>
            {host.last_synced_at !== null
              ? formatDateTime(host.last_synced_at)
              : "Never"}
          </dd>
        </div>
        <div>
          <dt>Pending edits</dt>
          <dd className="num">{summary.pending_ops}</dd>
        </div>
        <div>
          <dt>Audio cache</dt>
          <dd className="num">
            {formatMb(summary.cache_bytes)} / {host.cache_limit_mb} MB
          </dd>
        </div>
      </dl>

      <div className="details-actions">
        <button
          type="button"
          className="btn btn-primary"
          disabled={busy}
          onClick={() => void syncNow()}
        >
          <RefreshCw size={14} aria-hidden="true" />
          Sync now
        </button>
        <button
          type="button"
          className="btn"
          disabled={busy || summary.pinned_vibes.length === 0}
          onClick={() => void downloadPinned()}
        >
          <Download size={14} aria-hidden="true" />
          Download pinned
        </button>
        <button
          type="button"
          className="btn"
          aria-expanded={reconnecting}
          disabled={busy}
          onClick={() => setReconnecting(!reconnecting)}
        >
          <Wifi size={14} aria-hidden="true" />
          Reconnect
        </button>
        <button
          type="button"
          className="btn"
          disabled={busy}
          onClick={() => void unpair()}
        >
          <Unlink size={14} aria-hidden="true" />
          Unpair
        </button>
      </div>

      {reconnecting && (
        <ReconnectForm
          address={host.base_url}
          busy={busy}
          onSubmit={(address, code) => void reconnect(address, code)}
        />
      )}

      <div className="companion-prefs">
        <label className="field">
          <span>Audio quality</span>
          <select
            aria-label="Audio quality"
            value={host.audio_quality}
            onChange={(e) =>
              void updatePrefs(
                e.target.value as CompanionAudioQuality,
                host.cache_limit_mb,
              )
            }
          >
            {QUALITY_OPTIONS.map((opt) => (
              <option key={opt.value} value={opt.value}>
                {opt.label}
              </option>
            ))}
          </select>
        </label>

        <label className="field">
          <span>Cache limit</span>
          <select
            aria-label="Cache limit"
            value={host.cache_limit_mb}
            onChange={(e) =>
              void updatePrefs(host.audio_quality, Number(e.target.value))
            }
          >
            {CACHE_LIMIT_OPTIONS.map((mb) => (
              <option key={mb} value={mb}>
                {mb / 1024} GB
              </option>
            ))}
          </select>
        </label>
      </div>

      {vibes.length > 0 && (
        <div className="companion-pins">
          <h3>Pin Vibes for offline</h3>
          <div className="vibe-chip-list">
            {vibes.map((vibe) => {
              const slug = vibeSlug(vibe.path);
              const pinned = pinnedSet.has(slug);
              return (
                <button
                  key={vibe.id}
                  type="button"
                  className="btn btn-small"
                  aria-pressed={pinned}
                  onClick={() => void togglePin(slug, !pinned)}
                >
                  <Pin size={12} aria-hidden="true" />
                  {vibe.path}
                </button>
              );
            })}
          </div>
        </div>
      )}
    </div>
  );
}

/** Changes a paired Mac's address, or pairs with it again after a revoke. */
function ReconnectForm({
  address: current,
  busy,
  onSubmit,
}: {
  address: string;
  busy: boolean;
  onSubmit: (address: string, code: string) => void;
}) {
  const [address, setAddress] = useState(current);
  const [code, setCode] = useState("");
  return (
    <form
      className="companion-pair-form"
      onSubmit={(event) => {
        event.preventDefault();
        onSubmit(address.trim(), code.trim());
      }}
    >
      <p className="dim">
        Use this when your Mac has a new address. Your downloads, pins, and
        unsynced edits stay.
      </p>
      <label className="field">
        <span>Mac's address</span>
        <input
          type="text"
          inputMode="url"
          autoCapitalize="none"
          autoCorrect="off"
          value={address}
          onChange={(e) => setAddress(e.target.value)}
          required
        />
      </label>
      <label className="field">
        <span>New pairing code (only if this phone was revoked)</span>
        <input
          type="text"
          inputMode="numeric"
          value={code}
          onChange={(e) => setCode(e.target.value)}
        />
      </label>
      <button
        type="submit"
        className="btn btn-primary"
        disabled={busy || !address.trim()}
      >
        {code.trim() ? "Pair again" : "Save address"}
      </button>
    </form>
  );
}

function MobileCompanionCard() {
  const visible = useUi((s) => s.view === "settings");
  const [status, setStatus] = useState<CompanionClientStatus | null>(null);
  const [baseUrl, setBaseUrl] = useState("");
  const [code, setCode] = useState("");
  const [deviceName, setDeviceName] = useState(DEFAULT_PHONE_NAME);
  const [busy, setBusy] = useState(false);

  const refresh = useCallback(() => {
    backend
      .companionStatus()
      .then(setStatus, (error: unknown) =>
        notifyError(`Couldn't load companion status: ${errorMessage(error)}`),
      );
  }, []);

  useEffect(() => {
    if (visible) refresh();
  }, [visible, refresh]);

  const pair = async (event: React.FormEvent) => {
    event.preventDefault();
    const url = baseUrl.trim();
    const trimmedCode = code.trim();
    if (!url || !trimmedCode) return;
    setBusy(true);
    try {
      const result = await backend.companionPair(
        url,
        trimmedCode,
        deviceName.trim() || DEFAULT_PHONE_NAME,
      );
      await reloadAfterSync();
      setCode("");
      refresh();
      notify(`Paired and synced ${result.import.tracks_imported} tracks.`);
    } catch (error) {
      notifyError(`Pairing failed: ${errorMessage(error)}`);
    } finally {
      setBusy(false);
    }
  };

  const hosts = status?.hosts ?? [];

  return (
    <section className="card" aria-labelledby="settings-companion">
      <h2 id="settings-companion">Desktop companion</h2>
      <p className="dim">
        Pair with Overtone on your Mac to browse your library, stream tracks on
        tap, pin Vibes offline, and sync back your mobile edits.
      </p>

      {hosts.map((summary) => (
        <MobileHostPanel
          key={summary.host.host_id}
          summary={summary}
          onChanged={refresh}
        />
      ))}

      {hosts.length === 0 && (
        <form className="companion-pair-form" onSubmit={(e) => void pair(e)}>
          <label className="field">
            <span>Mac's address</span>
            <input
              type="text"
              inputMode="url"
              autoCapitalize="none"
              autoCorrect="off"
              placeholder="192.168.1.10:4242"
              value={baseUrl}
              onChange={(e) => setBaseUrl(e.target.value)}
              required
            />
          </label>
          <label className="field">
            <span>6-digit pairing code</span>
            <input
              type="text"
              inputMode="numeric"
              placeholder="123456"
              value={code}
              onChange={(e) => setCode(e.target.value)}
              required
            />
          </label>
          <label className="field">
            <span>Phone name</span>
            <input
              type="text"
              value={deviceName}
              onChange={(e) => setDeviceName(e.target.value)}
            />
          </label>
          <button
            type="submit"
            className="btn btn-primary"
            disabled={busy || !baseUrl.trim() || !code.trim()}
          >
            <Smartphone size={14} aria-hidden="true" />
            Pair and sync
          </button>
        </form>
      )}
    </section>
  );
}

export function CompanionCard() {
  return isAndroid() ? <MobileCompanionCard /> : <DesktopCompanionCard />;
}
