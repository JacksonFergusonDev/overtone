import { ZoomIn, ZoomOut } from "lucide-react";

/** Zoom out and in, for the toolbars of Track Inspector and Check inspection. */
export function SpectrogramZoomButtons({
  className,
  zoomed,
  zoomBy,
}: {
  /** Each toolbar has its own button style. */
  className: string;
  zoomed: boolean;
  zoomBy: (factor: number) => void;
}) {
  return (
    <>
      <button
        type="button"
        className={className}
        aria-label="Zoom out (-)"
        title="Zoom out (-)"
        disabled={!zoomed}
        onClick={() => zoomBy(1 / 1.5)}
      >
        <ZoomOut size={14} aria-hidden="true" />
      </button>
      <button
        type="button"
        className={className}
        aria-label="Zoom in (+)"
        title="Zoom in (+)"
        onClick={() => zoomBy(1.5)}
      >
        <ZoomIn size={14} aria-hidden="true" />
      </button>
    </>
  );
}
