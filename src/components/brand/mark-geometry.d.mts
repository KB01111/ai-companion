export type MarkVariant = "full" | "small";

export interface MarkArc {
  id: string;
  r: number;
  width: number;
  from: number;
  to: number;
}

export interface MarkSpark {
  r: number;
  orbit: number;
  angle: number;
}

export interface MarkShape {
  extent: number;
  core: { r: number; hot: number };
  arcs: MarkArc[];
  spark: MarkSpark | null;
}

export interface Point {
  x: number;
  y: number;
}

export const GRID: number;
export const CENTER: number;

export const BRAND: {
  teal: string;
  indigo: string;
  orchid: string;
  hot: string;
  tileTop: string;
  tileBottom: string;
  warning: string;
  danger: string;
};

export const GRADIENT: {
  x1: number;
  y1: number;
  x2: number;
  y2: number;
  stops: [number, string][];
};

export const MARK: Record<MarkVariant, MarkShape>;

export const TILE: {
  margin: Record<MarkVariant, number>;
  radius: number;
  fill: Record<MarkVariant, number>;
};

export function polar(radius: number, degrees: number, cx?: number, cy?: number): Point;
export function arcPath(arc: Pick<MarkArc, "r" | "from" | "to">): string;
export function sparkCenter(spark: Pick<MarkSpark, "orbit" | "angle">): Point;
export function sparkPath(spark: Pick<MarkSpark, "r" | "orbit" | "angle">, steps?: number): string;
export function gradientAt(x: number, y: number): number[];
export function hexToRgb(hex: string): number[];
export function markSvg(variant?: MarkVariant, options?: { tile?: boolean; size?: number }): string;
