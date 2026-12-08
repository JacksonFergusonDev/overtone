import { loadAppleFeatures, useApple } from "../store/apple";
import type { AppleFeature, AppleFeatures } from "../lib/types";

const NAMES: Record<keyof AppleFeatures, string> = {
  music_understanding: "Music Understanding",
  foundation_models: "Apple Intelligence",
};

const FALLBACK: Record<"setup" | "failed", string> = {
  setup: "Waiting on macOS before this can be used.",
  failed: "This Mac should support it, but it isn't working.",
};

/**
 * Explains Apple features this Mac should support but can't use yet. Shown
 * only when there is one: on Macs without the frameworks, and when
 * everything works, there is nothing to say.
 */
export function AppleCard() {
  const features = useApple((s) => s.features);
  const checking = useApple((s) => s.checking);
  if (!features) return null;
  const problems = (
    Object.entries(features) as [keyof AppleFeatures, AppleFeature][]
  ).filter(([, f]) => f.state === "setup" || f.state === "failed");
  if (problems.length === 0) return null;

  return (
    <section className="card" aria-labelledby="settings-apple">
      <header className="card-header">
        <div>
          <h2 id="settings-apple">Apple on-device features</h2>
          <p className="dim">
            This Mac supports these, so Overtone will offer them once they work.
            Until then they stay hidden.
          </p>
        </div>
      </header>
      <dl className="facts">
        {problems.map(([name, feature]) => (
          <div key={name}>
            <dt>{NAMES[name]}</dt>
            <dd>
              {feature.message ?? FALLBACK[feature.state as "setup" | "failed"]}
            </dd>
          </div>
        ))}
      </dl>
      <div className="details-actions">
        <button
          type="button"
          disabled={checking}
          onClick={() => void loadAppleFeatures(true)}
        >
          {checking ? "Checking…" : "Check again"}
        </button>
      </div>
    </section>
  );
}
