import { setPlaysColumn, useHistory } from "../store/history";
import { isAndroid } from "../lib/platform";
import { setTheme, useTheme, type Theme } from "../store/theme";

const OPTIONS: { theme: Theme; label: string; description: string }[] = [
  {
    theme: "overtone",
    label: "Overtone",
    description: "Navy panels and rounded controls.",
  },
  {
    theme: "instrument",
    label: "Instrument",
    description: "Near-black, fine lines, and monospaced readouts.",
  },
  {
    theme: "sleeve",
    label: "Sleeve",
    description: "Light: paper, black ink, and printed headings.",
  },
];

export function AppearanceCard() {
  const current = useTheme((s) => s.theme);
  const playsColumn = useHistory((s) => s.playsColumn);
  return (
    <section className="card" aria-labelledby="settings-appearance">
      <header className="card-header">
        <h2 id="settings-appearance">Appearance</h2>
      </header>
      <fieldset className="theme-picker">
        <legend className="visually-hidden">Theme</legend>
        {OPTIONS.map(({ theme, label, description }) => (
          <label key={theme} className="theme-option">
            <input
              type="radio"
              name="theme"
              value={theme}
              checked={current === theme}
              aria-labelledby={`theme-${theme}-label`}
              aria-describedby={`theme-${theme}-description`}
              onChange={() => setTheme(theme)}
            />
            <span className="theme-option-text">
              <span id={`theme-${theme}-label`} className="theme-option-label">
                {label}
              </span>
              <span id={`theme-${theme}-description`} className="dim small">
                {description}
              </span>
            </span>
            <span className={`theme-swatch ${theme}`} aria-hidden="true" />
          </label>
        ))}
      </fieldset>
      {!isAndroid() && (
        <label className="checkbox">
          <input
            type="checkbox"
            checked={playsColumn}
            onChange={(event) => setPlaysColumn(event.target.checked)}
          />
          <span>
            Show a Plays column in track lists
            <span className="dim small"> Counts come from History.</span>
          </span>
        </label>
      )}
    </section>
  );
}
