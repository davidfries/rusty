import { BinaryPredicate, NullableLabel, Point, origin } from "./types";

// NOTE: comments carry no type information for span queries.
export function scaled(p: Point, k: number): Point {
  return { x: p.x * k, y: p.y * k };
}

export const describe = (p: Point): string => "pt";

export function runPredicate(f: BinaryPredicate): boolean {
  return f(1, "ok");
}

export function labelOr(n: NullableLabel): string {
  return n ?? "none";
}

export const inlineArrow = (a: number, b?: string): boolean => a > 0 && b !== undefined;

export const singleArg = (p: Point) => p.x;

export const home: Point = origin;

export const stamp = new Date();
