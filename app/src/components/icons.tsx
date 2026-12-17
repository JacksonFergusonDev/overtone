import type { ReactNode, SVGProps } from "react";

/**
 * Overtone's own icons for its views, drawn from the parts of its brand mark: a solid main
 * line (the fundamental), a fainter line (the harmonic), and a node. Each shows
 * something from DJing or from what the feature does.
 *
 * Controls such as play, close, and search come from lucide-react,
 * which shares the 24-unit grid, 2-unit stroke, and round caps.
 */
export interface IconProps extends SVGProps<SVGSVGElement> {
  size?: number;
}

function Icon({
  size = 24,
  children,
  ...props
}: IconProps & { children: ReactNode }) {
  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={2}
      strokeLinecap="round"
      strokeLinejoin="round"
      {...props}
    >
      {children}
    </svg>
  );
}

/** The fainter second line. */
function Harmonic({ d }: { d: string }) {
  return <path className="icon-harmonic" d={d} />;
}

/** The dot where the lines meet. The sidebar tints it with the accent. */
function Node({ x, y, r = 2 }: { x: number; y: number; r?: number }) {
  return (
    <circle
      className="icon-node"
      cx={x}
      cy={y}
      r={r}
      fill="currentColor"
      stroke="none"
    />
  );
}

/** A record sliding out of its sleeve. */
export function LibraryIcon(props: IconProps) {
  return (
    <Icon {...props}>
      <path d="M4 4h10a1 1 0 0 1 1 1v14a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1Z" />
      <Harmonic d="M18.5 5.5a8.5 8.5 0 0 1 0 13" />
      <Node x={9} y={12} r={2.25} />
    </Icon>
  );
}

/** An ear: these tracks need a listen. */
export function ReviewIcon(props: IconProps) {
  return (
    <Icon {...props}>
      <path d="M6 9.5a6.5 6.5 0 0 1 13 0c0 4.5-4 4.7-4 8.2a3.8 3.8 0 0 1-7.2 1.7" />
      <Harmonic d="M9.8 9.5a2.8 2.8 0 0 1 5.4-.9" />
      <Node x={11.5} y={13.5} />
    </Icon>
  );
}

/** A spectrum that stops short, as a fake lossless file does. */
export function CheckIcon(props: IconProps) {
  return (
    <Icon {...props}>
      <path d="M4 9v11M8.5 4v16M13 7v13" />
      <Harmonic d="M17.5 17v3M21 19v1" />
      <Node x={19} y={7} />
    </Icon>
  );
}

/** Two records, one over the other. */
export function QuickDoubleIcon(props: IconProps) {
  return (
    <Icon {...props}>
      <circle cx="9" cy="14.5" r="6.5" />
      <Harmonic d="M10.5 5.6A5.75 5.75 0 1 1 18.0 13.7" />
      <Node x={9} y={14.5} />
    </Icon>
  );
}

/** The same wave twice. */
export function DuplicatesIcon(props: IconProps) {
  return (
    <Icon {...props}>
      <path d="M3 8.5c2-5.5 5-5.5 7.5-1.5s5.5 4 7.5-1" />
      <Harmonic d="M3 18.5c2-5.5 5-5.5 7.5-1.5s5.5 4 7.5-1" />
      <Node x={20.5} y={12} />
    </Icon>
  );
}

/** An eye made of a wave and its reflection. */
export function VisualizerIcon(props: IconProps) {
  return (
    <Icon {...props}>
      <path d="M2.5 12c3-4.7 6.2-7 9.5-7s6.5 2.3 9.5 7c-3 4.7-6.2 7-9.5 7s-6.5-2.3-9.5-7Z" />
      <Harmonic d="M8 12a4 4 0 0 1 8 0M8 12a4 4 0 0 0 8 0" />
      <Node x={12} y={12} />
    </Icon>
  );
}

/** A record label tag with a wave on it. */
export function VibeIcon(props: IconProps) {
  return (
    <Icon {...props}>
      <path d="M3 5a2 2 0 0 1 2-2h6.2a2 2 0 0 1 1.4.6l7.8 7.8a2 2 0 0 1 0 2.8l-6.2 6.2a2 2 0 0 1-2.8 0L3.6 12.6A2 2 0 0 1 3 11.2Z" />
      <Harmonic d="M10 13.5c1.5-2 2.5-1 3 0s1.5 1.5 3-.5" />
      <Node x={7.5} y={7.5} r={1.75} />
    </Icon>
  );
}

/** A patch cable between two sockets. */
export function SyncIcon(props: IconProps) {
  return (
    <Icon {...props}>
      <path d="M5 8.5v4.5a3.5 3.5 0 0 0 7 0v-2a3.5 3.5 0 0 1 7 0v4.5" />
      <circle className="icon-harmonic" cx="19" cy="18.5" r="2.5" />
      <Node x={5} y={5.5} r={2.75} />
    </Icon>
  );
}

/** A mixer knob. */
export function SettingsIcon(props: IconProps) {
  return (
    <Icon {...props}>
      <circle cx="12" cy="13" r="5.5" />
      <Harmonic d="M5.3 19.7a9.5 9.5 0 1 1 13.4 0" />
      <path d="M12 13l2.2-2.2" />
    </Icon>
  );
}
