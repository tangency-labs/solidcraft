// Full-buffer LSP. URIs are opaque keys and never opened as files.
import { analyze, complete, definition, documentSymbols, type Analysis, type Diagnostic } from "./analysis.ts";
import { check, type Report, type Tools } from "./engine.ts";

type Id = number | string | null;
type Message = { jsonrpc: "2.0"; id?: Id; method?: string; params?: any; result?: unknown; error?: { code: number; message: string } };
type Document = {
  version: number;
  text: string;
  analysis?: Analysis;
  abort: AbortController;
  timer?: ReturnType<typeof setTimeout>;
  snapshot?: Report["snapshot"];
};

export class Server {
  private docs = new Map<string, Document>();
  private shutdown = false;

  constructor(private send: (m: Message) => void, private tools: Tools,
              private validate = check, private delay = 200) {}

  private emit(method: string, params: object) {
    this.send({ jsonrpc: "2.0", method, params });
  }

  private publish(uri: string, version: number, diagnostics: Diagnostic[], scope: string) {
    this.emit("textDocument/publishDiagnostics", { uri, version, diagnostics: diagnostics.map(d => ({ ...d, source: "solidcraft" })) });
    this.emit("solidcraft/status", { uri, version, scope });
  }

  private close(uri: string) {
    const doc = this.docs.get(uri);
    if (doc) {
      clearTimeout(doc.timer);
      doc.abort.abort();
      this.docs.delete(uri);
    }
    return doc;
  }

  dispose() {
    for (const uri of this.docs.keys()) this.close(uri);
  }

  private update(uri: string, version: number, text: string, open: boolean) {
    const previous = this.docs.get(uri);
    if (!Number.isSafeInteger(version) || typeof text !== "string" || (!open && (!previous || previous.version >= version))) return;
    this.close(uri);
    const doc: Document = { version, text, abort: new AbortController(), snapshot: previous?.snapshot };
    this.docs.set(uri, doc);
    this.publish(uri, version, [], "pending");
    doc.timer = setTimeout(async () => {
      try {
        const a = doc.analysis ??= analyze(text);
        const result = await this.validate(uri, a, this.tools, doc.abort.signal, doc.snapshot);
        if (doc !== this.docs.get(uri)) return;
        doc.snapshot = result.snapshot ?? doc.snapshot;
        this.publish(uri, version, result.diagnostics, result.scope);
      } catch {
        if (doc !== this.docs.get(uri)) return;
        const start = { line: 0, character: 0 };
        this.publish(uri, version, [{ range: { start, end: start }, severity: 2, code: "untested",
          message: "Could not analyze this buffer. Geometry untested." }], "untested");
      }
    }, this.delay);
  }

  receive({ id, method, params }: Message) {
    const result = (value: unknown) => {
      if (id !== undefined) this.send({ jsonrpc: "2.0", id, result: value });
    };
    const error = (code: number, message: string) => {
      if (id !== undefined) this.send({ jsonrpc: "2.0", id, error: { code, message } });
    };
    if (method === "exit") {
      this.dispose();
      return this.shutdown ? 0 : 1;
    }
    if (this.shutdown) return error(-32600, "Server has shut down");
    const d = params?.textDocument;
    const uri = d?.uri;
    switch (method) {
      case "initialize":
        return result({ capabilities: { positionEncoding: "utf-16", textDocumentSync: 1, definitionProvider: true, documentSymbolProvider: true,
          completionProvider: { triggerCharacters: ["<", ".", '"', "{"] } } });
      case "shutdown":
        this.shutdown = true;
        this.dispose();
        return result(null);
      case "textDocument/didOpen":
        if (typeof uri === "string") this.update(uri, d.version, d.text, true);
        return;
      case "textDocument/didChange": {
        const changes = params?.contentChanges;
        if (typeof uri === "string" && Array.isArray(changes) && changes.length === 1 && !changes[0]?.range)
          this.update(uri, d.version, changes[0]?.text, false);
        return;
      }
      case "textDocument/didClose":
        if (this.close(uri)) this.emit("textDocument/publishDiagnostics", { uri, diagnostics: [] });
        return;
      case "textDocument/documentSymbol":
      case "textDocument/completion":
      case "textDocument/definition": {
        const doc = this.docs.get(uri);
        if (!doc) return result(null);
        try {
          const a = doc.analysis ??= analyze(doc.text);
          if (method === "textDocument/documentSymbol") return result(documentSymbols(a));
          if (method === "textDocument/completion") return result(complete(a, params.position));
          const range = definition(a, params.position);
          return result(range ? { uri, range } : null);
        } catch {
          return error(-32602, "Invalid position or source");
        }
      }
      default:
        return error(-32601, "Unknown method");
    }
  }
}

export function frame(message: Message) {
  const json = JSON.stringify(message);
  return "Content-Length: " + Buffer.byteLength(json) + "\r\n\r\n" + json;
}

export async function* messages(input: AsyncIterable<Uint8Array>) {
  let buffer: Buffer = Buffer.alloc(0);
  let cursor = 0;
  let length: number | undefined;
  for await (const chunk of input) {
    let rest = Buffer.from(chunk);
    if (!rest.length) continue;
    while (rest.length) {
      if (length === undefined) {
        const headers = Buffer.concat([buffer, rest]);
        const end = headers.indexOf("\r\n\r\n");
        if (end > 8192 || (end < 0 && headers.length > 8192)) throw Error("Oversized LSP header");
        if (end < 0) { buffer = headers; break; }
        const raw = /^Content-Length:\s*(\d+)\s*$/im.exec(headers.toString("ascii", 0, end))?.[1];
        length = Number(raw);
        if (!Number.isSafeInteger(length) || length < 2 || length > 128 * 1024 * 1024) throw Error("Invalid LSP message size");
        rest = headers.subarray(end + 4);
        buffer = Buffer.alloc(length);
        cursor = 0;
      }
      const bytes = Math.min(rest.length, length - cursor);
      rest.copy(buffer, cursor, 0, bytes);
      cursor += bytes;
      rest = rest.subarray(bytes);
      if (cursor === length) {
        yield JSON.parse(buffer.toString("utf8")) as Message;
        length = undefined;
        buffer = Buffer.alloc(0);
      }
    }
  }
}

if (import.meta.main) {
  const server = new Server(m => process.stdout.write(frame(m)), {
    reader: process.env.SOLIDCRAFT_TSX_RUNTIME, cli: process.env.SOLIDCRAFT_CLI,
  });
  try {
    for await (const message of messages(process.stdin)) {
      const exit = server.receive(message);
      if (exit !== undefined) {
        process.exitCode = exit;
        break;
      }
    }
  } finally {
    server.dispose();
  }
}
