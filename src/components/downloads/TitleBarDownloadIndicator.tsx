import { Download } from "lucide-react";
import { useNavigate } from "react-router-dom";

import type { DownloadProgress, DownloadStatus } from "../../lib/api/downloads";
import { getString } from "../../lib/i18n/index";
import { useDownloadStore } from "../../store/useDownloadStore";

const RUNNING = new Set<DownloadStatus>(["queued", "downloading", "paused", "waitingForNetwork", "muxing"]);

const RING_RADIUS = 11;
const RING_LENGTH = 2 * Math.PI * RING_RADIUS;

/** Every download still in flight, oldest first. */
export function useRunningDownloads(): DownloadProgress[] {
  const active = useDownloadStore((state) => state.active);
  return Object.values(active).filter((item) => RUNNING.has(item.status));
}

/** The share of `items` already on disk, or null while no item knows its size. */
export function overallFraction(items: DownloadProgress[]): number | null {
  let total = 0;
  let done = 0;
  for (const item of items) {
    if (!item.totalBytes || item.totalBytes <= 0) continue;
    total += item.totalBytes;
    done += Math.min(item.downloadedBytes, item.totalBytes);
  }
  return total > 0 ? done / total : null;
}

/**
 * A download button in the title bar, shown while anything is downloading: a ring fills with
 * the overall progress and a number counts the downloads. It stays after the corner card is
 * closed, so a download never runs out of sight. A click opens the download, or the
 * Downloads page when several are running.
 */
export function TitleBarDownloadIndicator() {
  const running = useRunningDownloads();
  const openActivity = useDownloadStore((state) => state.openActivity);
  const navigate = useNavigate();

  if (running.length === 0) return null;

  const fraction = overallFraction(running);
  const percent = fraction == null ? null : Math.round(fraction * 100);
  const allPaused = running.every((item) => item.status === "paused");
  const label =
    running.length === 1
      ? getString("download_indicator_one", running[0]!.title, percent == null ? "…" : `${percent}%`)
      : getString("download_indicator_many", running.length, percent == null ? "…" : `${percent}%`);

  return (
    <button
      type="button"
      aria-label={label}
      title={label}
      onClick={() => {
        if (running.length === 1) openActivity(running[0]!.id);
        else navigate("/downloads");
      }}
      className="relative z-10 me-1 flex h-[calc(var(--app-titlebar-height)-8px)] shrink-0 items-center gap-1.5 rounded-full px-2 text-on-surface-variant transition-colors duration-200 ease-out hover:bg-on-surface/10 hover:text-on-surface"
    >
      <span className="relative grid h-6 w-6 place-items-center">
        <svg viewBox="0 0 26 26" className="absolute inset-0 h-full w-full -rotate-90" aria-hidden="true">
          <circle cx="13" cy="13" r={RING_RADIUS} fill="none" strokeWidth="2.5" className="stroke-on-surface/15" />
          {fraction == null ? (
            <circle
              cx="13"
              cy="13"
              r={RING_RADIUS}
              fill="none"
              strokeWidth="2.5"
              strokeLinecap="round"
              strokeDasharray={`${RING_LENGTH / 4} ${RING_LENGTH}`}
              className="origin-center animate-spin stroke-[var(--color-primary)]"
            />
          ) : (
            <circle
              cx="13"
              cy="13"
              r={RING_RADIUS}
              fill="none"
              strokeWidth="2.5"
              strokeLinecap="round"
              strokeDasharray={RING_LENGTH}
              strokeDashoffset={RING_LENGTH * (1 - fraction)}
              className={`stroke-[var(--color-primary)] transition-[stroke-dashoffset] duration-200 ease-out ${allPaused ? "opacity-45" : ""}`}
            />
          )}
        </svg>
        <Download size={12} strokeWidth={2.25} className={allPaused ? "" : "animate-pulse"} />
      </span>
      <span className="font-mono text-[11px] tabular-nums">
        {percent == null ? "" : `${percent}%`}
        {running.length > 1 ? ` · ${running.length}` : ""}
      </span>
    </button>
  );
}
