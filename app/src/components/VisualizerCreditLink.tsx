import { backend } from "../lib/backend";
import { ExternalLink } from "lucide-react";
import type { VisualizerCredit } from "../lib/visualizer/credits";

/** Names the author a visualizer builds on and opens their work in the browser. */
export function VisualizerCreditLink({ credit }: { credit: VisualizerCredit }) {
  return (
    <a
      className="visualizer-credit"
      href={credit.url}
      onClick={(event) => {
        // The app's own window must stay on the app.
        event.preventDefault();
        void backend.setOpenLink(credit.url).catch(() => undefined);
      }}
    >
      {credit.work} by {credit.author}
      <ExternalLink size={12} aria-hidden="true" />
    </a>
  );
}
