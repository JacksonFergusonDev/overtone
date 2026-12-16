import { Download, RefreshCw } from "lucide-react";
import { useEffect, useState } from "react";
import { backend, errorMessage } from "../lib/backend";
import {
  canInstallAndroidPackages,
  installAndroidApk,
  isAndroid,
} from "../lib/platform";
import type { AndroidUpdateProgress, AndroidUpdateStatus } from "../lib/types";
import { notify, notifyError } from "../store/toasts";
import { ProgressBar } from "./SettingsView";

function shortSha(sha: string | null | undefined): string {
  if (!sha) return "local";
  return sha.slice(0, 7);
}

function formatMb(bytes: number): string {
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

/** Checks for and installs newer Android APKs from the rolling `android-latest` prerelease. */
export function AndroidUpdateCard() {
  const [status, setStatus] = useState<AndroidUpdateStatus | null>(null);
  const [checking, setChecking] = useState(false);
  const [downloading, setDownloading] = useState(false);
  const [progress, setProgress] = useState<AndroidUpdateProgress | null>(null);
  const [downloadedPath, setDownloadedPath] = useState<string | null>(null);
  const [awaitingPermission, setAwaitingPermission] = useState(false);

  useEffect(() => {
    if (!awaitingPermission) return;
    const onReturn = () => {
      if (canInstallAndroidPackages()) {
        setAwaitingPermission(false);
      }
    };
    document.addEventListener("visibilitychange", onReturn);
    window.addEventListener("focus", onReturn);
    return () => {
      document.removeEventListener("visibilitychange", onReturn);
      window.removeEventListener("focus", onReturn);
    };
  }, [awaitingPermission]);

  if (!isAndroid()) return null;

  const check = async () => {
    setChecking(true);
    try {
      const result = await backend.androidUpdateCheck();
      setStatus(result);
      if (!result.update_available) {
        notify("You're already on the latest Android build.");
      }
    } catch (error) {
      notifyError(`Update check failed: ${errorMessage(error)}`);
    } finally {
      setChecking(false);
    }
  };

  const launchInstaller = (apkPath: string) => {
    const outcome = installAndroidApk(apkPath);
    if (outcome.status === "launched") {
      setAwaitingPermission(false);
      notify("Installer opened. Tap Update to finish installing.");
    } else if (outcome.status === "needs_permission") {
      setAwaitingPermission(true);
      notify(
        'Allow "Install unknown apps" for Overtone, then return and tap Install update.',
      );
    } else if (outcome.status === "unavailable") {
      notifyError("APK installer is only available inside the Android app.");
    } else {
      notifyError(`Couldn't open installer: ${outcome.message}`);
    }
  };

  const downloadAndInstall = async () => {
    if (downloadedPath) {
      launchInstaller(downloadedPath);
      return;
    }
    setDownloading(true);
    setProgress(null);
    try {
      const apkPath = await backend.androidUpdateDownload((next) => {
        setProgress(next);
      });
      setDownloadedPath(apkPath);
      launchInstaller(apkPath);
    } catch (error) {
      notifyError(`Couldn't download update: ${errorMessage(error)}`);
    } finally {
      setDownloading(false);
    }
  };

  const progressFraction =
    progress && progress.total_bytes > 0
      ? Math.min(1, progress.downloaded_bytes / progress.total_bytes)
      : null;

  const progressLabel = progress
    ? progress.total_bytes > 0
      ? `${formatMb(progress.downloaded_bytes)} / ${formatMb(progress.total_bytes)}`
      : formatMb(progress.downloaded_bytes)
    : "Downloading APK...";

  return (
    <section className="card" aria-labelledby="settings-android-update">
      <div className="card-head">
        <h2 id="settings-android-update">App updates</h2>
        <div className="row-actions">
          <button
            type="button"
            className="btn"
            disabled={checking || downloading}
            onClick={() => void check()}
          >
            <RefreshCw size={14} aria-hidden="true" />
            {checking ? "Checking..." : "Check for update"}
          </button>
          {(status?.update_available || downloadedPath) && (
            <button
              type="button"
              className="btn btn-primary"
              disabled={downloading}
              onClick={() => void downloadAndInstall()}
            >
              <Download size={14} aria-hidden="true" />
              {downloading
                ? "Downloading..."
                : downloadedPath
                  ? "Install update"
                  : "Download & install"}
            </button>
          )}
        </div>
      </div>

      <p className="hint">
        Checks the rolling <code>android-latest</code> build from{" "}
        <code>main</code>, verifies its SHA-256 digest, and launches Android's
        in-place installer.
      </p>

      {status && (
        <dl className="facts">
          <div>
            <dt>Installed</dt>
            <dd className="mono">
              build {status.current_version_code} (
              {shortSha(status.current_commit_sha)})
            </dd>
          </div>
          <div>
            <dt>Latest</dt>
            <dd className="mono">
              build {status.latest.version_code} (
              {shortSha(status.latest.commit_sha)}) ·{" "}
              {formatMb(status.latest.apk_size)}
            </dd>
          </div>
          <div>
            <dt>Status</dt>
            <dd>
              {status.update_available ? "Update available" : "Up to date"}
            </dd>
          </div>
        </dl>
      )}

      {downloading && (
        <ProgressBar value={progressFraction} label={progressLabel} />
      )}

      {awaitingPermission && downloadedPath && (
        <div className="banner banner-warn" role="status">
          <span>
            Enable "Allow from this source" in Android settings, then tap
            Install update.
          </span>
        </div>
      )}
    </section>
  );
}
