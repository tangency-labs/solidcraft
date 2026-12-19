import { expect, test } from "bun:test";
import { resolve } from "node:path";
import ts from "typescript";

test("editor completions follow the ref descriptor, including local catalogs", () => {
  const dir = resolve(import.meta.dir,"..");
  const names = ["refs-contract", "refs-lid"].map(file => resolve(dir,"examples",file+".tsx"));
  const service = ts.createLanguageService({
    readFile: ts.sys.readFile,
    fileExists: ts.sys.fileExists,
    directoryExists: ts.sys.directoryExists,
    useCaseSensitiveFileNames: () => ts.sys.useCaseSensitiveFileNames,
    getCurrentDirectory: () => dir,
    getCompilationSettings: () => ({
      target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ESNext,
      moduleResolution: ts.ModuleResolutionKind.Bundler, jsx:ts.JsxEmit.ReactJSX,
      paths:{solidcraft:[resolve(dir,"src/index.ts")]}, strict:true, types:[],
    }),
    getScriptFileNames: () => names,
    getScriptVersion: () => "1",
    getScriptSnapshot: file => {
      const src = ts.sys.readFile(file);
      return src === undefined ? undefined : ts.ScriptSnapshot.fromString(src);
    },
    getDefaultLibFileName: opts => ts.getDefaultLibFilePath(opts),
  });
  try {
    function complete(file:string,receiver:string) {
      const source = ts.sys.readFile(file)!;
      const point = source.indexOf(receiver) + receiver.length;
      return service.getCompletionsAtPosition(file,point,{})?.entries.map(e=>e.name).sort();
    }
    expect(complete(names[0]!, "pelvis.")).toEqual(["body","leftMount","rightMount","top"]);
    expect(complete(names[0]!, "leftLeg.")).toEqual(["body","hip"]);
    expect(complete(names[1]!, "cover.")).toEqual(["hinge","shell"]);
  } finally {
    service.dispose();
  }
});
