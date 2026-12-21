// solidcraft: SolidCraft from TypeScript. Parts written as TSX build real SolidCraft designs
// (.sc) with editable history and parameters; `Session` runs any engine command directly.
export { defineParams, parameterEntries, model, link, Lin, type Expression, type ParamSchema, type ParamSpec, type ParamValues, type Module } from "./params.ts";
export { edges, Sel, resolveEdges, type ModelEdge } from "./select.ts";
export { build, buildHistory, reopen, type BuildOptions, type HistoryBuildOptions, type BuildResult, type BodyMeasure } from "./build.ts";
export { Compiler, CompileError, type CompileReport } from "./compile.ts";
export { documentToTsx } from "./to-tsx.ts";
export { historyToDocument, historyToTsx, type HistoryDocument, type HistoryFeature, type HistoryParameter, type FeatureId } from "./history.ts";
export { Session, type SessionOptions } from "./session.ts";
export { locateCli, SolidCraftError } from "./cli.ts";
export { assembly, box, hole, linearPattern, linkedDesign, native, op, part, render, Fragment, type Element, type Node, type Operation, type Component } from "./element.ts";
export { nativeFields, type NativeId, type NativeOperation } from "./native.ts";
export type { ProfileOperation } from "./elements.ts";
export { component, revolute } from "./element.ts";
export { ref, useRef, defineComponent, Pelvis, Leg, type ComponentRef, type ComponentProps, type RevoluteProps } from "./refs.ts";
export type { CommandId, CommandParams } from "./generated/commands.ts";
