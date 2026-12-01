import { translate } from "./locale";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export type Point = [number, number];
export type View = { origin: Point; width: number; height: number; offset?: Point };
export type Kind = "empty" | "number" | "text" | "bool" | "object" | "program";
export type InputKind = "empty" | "number" | "text" | "bool";
export type ProgramStatus = "idle" | "pending" | "queued" | "running" | "waiting" | "failed" | "cancelled";
export type CellColors = { background: string | null; foreground: string | null; font_size?: number | null };
export type Cell = { x: number; y: number; kind: Kind; value: string; marked: boolean; colors?: CellColors | null; status: ProgramStatus | null };
export type Coordinates = { cells: Point[]; sheet_ids?: number[]; remaining: number };
export type Selected = {
  colors?: CellColors | null;
  kind: Kind;
  value: string;
  input: string | null;
  source: string | null;
  status: ProgramStatus | null;
  last_run?: { id: number; trigger: Trigger };
  run?: { id: number; trigger: Trigger; waiting: { kind: "http" | "program"; cell?: Point } | null };
  selection_size: number | null;
  selection_cells: Coordinates | null;
  has_result: boolean;
  mode: "manual" | "reactive" | null;
  dependencies: Coordinates | null;
  dependents: Coordinates | null;
  triggers: Coordinates | null;
  program_error: CoreError | null;
};
export type CoreError = { kind: string; message: string; location?: Point | null };
export type RunEvent = { program: Point; triggers: Coordinates; changed: boolean; cancelled?: boolean; error: CoreError | null };
export type Trigger = "workbook" | "api" | "program";
export type HostRun = { id: number; sheet_id?: number; cancelled?: boolean; program: Point; trigger: Trigger; error: CoreError | null };
export type SheetInfo = { id: number; name: string };
export type Snapshot = {
  revision?: number;
  sheet_id?: number;
  sheets?: SheetInfo[];
  row_font_sizes?: Record<number, number>;
  can_undo?: boolean;
  can_redo?: boolean;
  history_locked?: boolean;
  schedule_paused?: boolean;
  contents?: string;
  saved?: boolean;
  file_path?: string | null;
  events?: RunEvent[];
  queued_programs?: number;
  host_runs?: HostRun[];
  run_id?: number;
  api_origin?: string | null;
  cells: Cell[];
  selected: Selected;
  error: CoreError | null;
};
export type Action =
  | { action: "inspect" | "run" | "clear_program" | "delete_sheet" | "export_workbook" | "schedule_wave" | "cancel_run" | "undo" | "redo" }
  | { action: "initialize"; sheet_name?: string }
  | { action: "set_font_size"; size: number | null; areas?: PrintArea[] }
  | { action: "create_sheet" | "rename_sheet" | "copy_sheet" | "new_workbook"; name: string }
  | { action: "move_sheet"; index: number }
  | { action: "set_schedule_paused"; paused: boolean }
  | { action: "import_workbook"; contents: string }
  | { action: "set_mode"; reactive: boolean }
  | { action: "set_colors"; colors: CellColors }
  | { action: "change_kind"; kind: InputKind }
  | { action: "set"; kind: InputKind; text: string }
  | { action: "set_many"; edits: { cell: Point; kind: InputKind; text: string }[] }
  | { action: "create" | "update"; source: string };

type Request = View & Action & { selected: Point };
export type PrintArea = [number, number, number, number];
export type PrintSheet = { bounds: PrintArea; cells: [number, number, string, (CellColors | null)?][] };
type PrintRequest = View & { action: "print_sheet"; selected: Point; areas: PrintArea[] };
export type PrintResponse = { sheet?: PrintSheet; error?: CoreError };
type WorkbookResponse = Snapshot | PrintResponse;
let worker: Worker | undefined;
let wasm: string | undefined;
const pending = new Map<number, { resolve: (data: WorkbookResponse) => void; reject: (error: Error) => void }>();
let sequence = 0;

function ensureWorker() {
  if (worker) return worker;
  const code = document.getElementById("lattice-worker")!.textContent!;
  const url = URL.createObjectURL(new Blob([code], { type: "text/javascript" }));
  try {
    worker = new Worker(url);
  } finally {
    URL.revokeObjectURL(url);
  }
  wasm = document.getElementById("lattice-wasm")!.textContent!.trim();
  worker.onmessage = ({ data }) => {
    const waiting = pending.get(data.id);
    pending.delete(data.id);
    if (data.error) waiting?.reject(new Error(data.error));
    else waiting?.resolve(data.result);
  };
  worker.onerror = event => {
    for (const waiting of pending.values()) waiting.reject(new Error(event.message || translate[document.documentElement.lang === "en" ? "en" : "zh-CN"]("Virel 内核启动失败", "Could not start the Virel engine")));
    pending.clear();
    worker?.terminate();
    worker = undefined;
  };
  return worker;
}

export const desktop = "__TAURI_INTERNALS__" in window;
const served = document.getElementById("root")?.dataset.latticeHost === "true";
export const nativeWorkflow = desktop || served;

export function dispatch(request: Request, sheetId?: number): Promise<Snapshot>;
export function dispatch(request: PrintRequest, sheetId?: number): Promise<PrintResponse>;
export function dispatch(request: Request | PrintRequest, sheetId = 1): Promise<WorkbookResponse> {
  const scoped = { ...request, sheet_id: sheetId };
  if (desktop) return invoke("dispatch_gui", { request: scoped });
  if (served) {
    return fetch("/_lattice/workbook", {
      method: "POST",
      headers: { "Content-Type": "application/json", "X-Lattice-Workbook": "1" },
      body: JSON.stringify(scoped),
    }).then(async response => {
      if (!response.ok) throw new Error(translate[document.documentElement.lang === "en" ? "en" : "zh-CN"](`工作簿连接失败 (${response.status})`, `Could not connect to workbook (${response.status})`));
      return response.json() as Promise<WorkbookResponse>;
    });
  }
  const host = ensureWorker();
  const id = ++sequence;
  return new Promise((resolve, reject) => {
    pending.set(id, { resolve, reject });
    try {
      host.postMessage({ id, request: scoped, wasm });
      wasm = undefined;
    } catch (error) {
      pending.delete(id);
      reject(error);
    }
  });
}

export function observeRuntime(onChange: () => void) {
  return listen<number>("lattice:changed", onChange);
}

export function nativeFile(operation: "open" | "save" | "save_as") {
  return invoke<{ cancelled?: boolean; sheet_id?: number; saved?: boolean }>("workbook_file", { operation });
}
