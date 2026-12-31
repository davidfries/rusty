import { Camera, Point, PointMap, TreeNode } from "@/lib/types";
import type { AliasedPoint } from "../../lib/barrel";

const EMOJI_LABEL = "🌦️ point marker";

export type Swatch = { fill: string; ink: string };

export function scalePoint(p: Point, factor: number = 1): Point {
  return { x: p.x * factor, y: p.y * factor };
}

export function checkOffset(p: Point, by: AliasedPoint): number {
  const dx = p.x + by.x;
  const dy = p.y + by.y;
  return Math.hypot(dx, dy);
}

export const defaultCamera: Camera = {
  center: { x: 1.5, y: 2.5 },
  scale: 200,
};

export function cameraCenterX(c: Camera): number {
  return c.center.x;
}

export const points: Point[] = [
  { x: 0, y: 0 },
  { x: 3, y: 4 },
];

export const pointLookup: PointMap = { origin: { x: 0, y: 0 } };

export const maybePoint: Point | undefined = undefined;
export const viaOptChain = maybePoint?.x;

export const pointTuple: [Point, number] = [{ x: 1, y: 2 }, 5];

export function applyTransform<T>(value: T, fn: (v: T) => T): T {
  return fn(value);
}

export function pickLabel(label?: string): string {
  return label ?? "none";
}

export const nodeCount = (root: TreeNode): number => root.children.length;
export { EMOJI_LABEL };
