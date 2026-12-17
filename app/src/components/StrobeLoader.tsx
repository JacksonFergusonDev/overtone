/**
 * Overtone's loading indicator: the strobe dots on a turntable's platter edge.
 * On a deck they stand still when the speed is right; here they creep round
 * while the work runs, and the indicator goes away once it's done.
 */
const DOTS = 12;

export function StrobeLoader({
  size = 14,
  className,
}: {
  size?: number;
  className?: string;
}) {
  return (
    <svg
      className={`strobe-loader${className ? ` ${className}` : ""}`}
      xmlns="http://www.w3.org/2000/svg"
      width={size}
      height={size}
      viewBox="0 0 24 24"
      aria-hidden="true"
    >
      <circle
        className="icon-harmonic"
        cx="12"
        cy="12"
        r="10.5"
        fill="none"
        stroke="currentColor"
        strokeWidth="1"
      />
      <g className="strobe-loader-dots" fill="currentColor">
        {Array.from({ length: DOTS }, (_, i) => {
          const angle = (i / DOTS) * Math.PI * 2;
          return (
            <circle
              key={i}
              cx={12 + Math.cos(angle) * 7.75}
              cy={12 + Math.sin(angle) * 7.75}
              r={i % 2 === 0 ? 1.5 : 0.9}
            />
          );
        })}
      </g>
      <circle className="icon-node" cx="12" cy="12" r="2" fill="currentColor" />
    </svg>
  );
}
