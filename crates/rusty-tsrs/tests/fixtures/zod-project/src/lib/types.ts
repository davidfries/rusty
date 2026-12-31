import { z } from "zod";

export const pointSchema = z.object({
  x: z.number().finite().min(-10).max(10),
  y: z.number().finite().min(-10).max(10),
});
export type Point = z.infer<typeof pointSchema>;

export const cameraSchema = z.object({
  center: pointSchema,
  scale: z.number().min(150).max(1000),
  label: z.string().optional(),
});
export type Camera = z.infer<typeof cameraSchema>;

export type LabelSize = "small" | "normal" | "large";
export type Status = "Verified" | "Close" | "Busted";
export type PointMap = Record<string, Point>;
export type PartialPoint = Partial<Point>;

export interface TreeNode {
  value: number;
  children: TreeNode[];
}

export interface BoxProps {
  origin: Point;
  title?: string;
  onSelect: (p: Point, button?: number) => boolean;
}
