/** How well a track follows another, as Quick Double scores it. */
export function Score({ score }: { score: number | null }) {
  const look =
    score === null || score < 50 ? "dim" : score >= 75 ? "ok" : "warn";
  return (
    <span
      className={`qd-cand-score num ${look}`}
      title="How well the tempo, key, and vocals match"
    >
      {score}
    </span>
  );
}
