export interface Point {
  x: number;
  y: number;
}

export type NullableLabel = string | null;

export type BinaryPredicate = (a: number, b?: string) => boolean;

export const origin: Point = { x: 0, y: 0 };

export function distance(p: Point, q: Point): number {
  return Math.hypot(p.x - q.x, p.y - q.y);
}
