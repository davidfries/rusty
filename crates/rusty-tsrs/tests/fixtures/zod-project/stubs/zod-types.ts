// Self-contained, offline type-level subset of zod's schema -> output-type mapping.
// Mirrors real zod's `import * as z` module namespace shape and `_output` inference pattern so
// tests never need `npm install` or `node_modules`.
export type ZodRawShape = Record<string, ZodTypeAny>;
export type ZodTypeAny = ZodType<any, any>;
export type baseObjectOutputType<Shape extends ZodRawShape> = {
  [K in keyof Shape]: Shape[K]["_output"];
};
export type TypeOf<T extends ZodTypeAny> = T["_output"];
export type input<T extends ZodTypeAny> = T["_input"];
export { TypeOf as infer };

export declare class ZodType<Output = any, Input = Output> {
  readonly _output: Output;
  readonly _input: Input;
  optional(): ZodType<Output | undefined, Input | undefined>;
  nullable(): ZodType<Output | null, Input | null>;
  min(n: number): this;
  max(n: number): this;
  finite(): this;
  regex(re: RegExp): this;
}
export declare class ZodString extends ZodType<string, string> {}
export declare class ZodNumber extends ZodType<number, number> {}
export declare class ZodBoolean extends ZodType<boolean, boolean> {}
export declare class ZodArray<T extends ZodTypeAny> extends ZodType<Array<T["_output"]>, Array<T["_input"]>> {}
export declare class ZodObject<Shape extends ZodRawShape> extends ZodType<baseObjectOutputType<Shape>, baseObjectOutputType<Shape>> {
  shape: Shape;
}
export declare class ZodEnum<T extends readonly [string, ...string[]]> extends ZodType<T[number], T[number]> {}

export declare function object<Shape extends ZodRawShape>(shape: Shape): ZodObject<Shape>;
export declare function string(): ZodString;
export declare function number(): ZodNumber;
export declare function boolean(): ZodBoolean;
export declare function array<T extends ZodTypeAny>(el: T): ZodArray<T>;
export declare function enumType<T extends readonly [string, ...string[]]>(vals: T): ZodEnum<T>;
export { enumType as enum };
