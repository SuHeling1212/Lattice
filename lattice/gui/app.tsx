import { createRoot } from "react-dom/client";
import { Fragment, useCallback, useEffect, useRef, useState, type FormEvent } from "react";
import {
  Button, Dialog, DialogActions, DialogBody, DialogContent, DialogSurface, DialogTitle, FluentProvider,
  Input, Menu, MenuItem, MenuList, MenuPopover, MenuTrigger, Select, Slider, Tab, TabList, Toolbar, ToolbarButton, ToolbarDivider, Tooltip, webDarkTheme, webLightTheme,
} from "@fluentui/react-components";
import {
  Add16Regular, ArrowLeft16Regular, ArrowRedo16Regular, ArrowUndo16Regular, BookOpen16Regular, Checkmark16Regular, ChevronDown16Regular, Code16Regular,
  Delete16Regular, Dismiss16Regular, DocumentAdd16Regular, DocumentBulletList16Regular, DocumentPdf16Regular,
  Edit16Regular, FolderOpen16Regular, Globe16Regular, PanelRight16Regular, Pause16Filled, Play16Filled,
  PlayCircle16Regular, QuestionCircle16Regular, Save16Regular, SaveMultiple16Regular, Search16Regular,
  Search20Regular, Stop16Regular, Table16Regular, TextFontSize16Regular, WeatherMoon16Regular,
  WeatherSunny16Regular, ZoomFit16Regular,
} from "@fluentui/react-icons";
import { desktop, dispatch, nativeFile, nativeWorkflow, observeRuntime, type Action, type Coordinates, type CoreError, type InputKind, type Point, type Snapshot, type View } from "./engine";
import { errorLabel, initialLocale, LocaleContext, translate, type Locale } from "./locale";
import { CellColorMenu } from "./cell-color-menu";
import { PdfExport } from "./pdf-export";
import { ResizeHandle } from "./resize-handle";
import { VirelEditor } from "./virel-editor";
import { bounds, cellKey, Grid, MAX_COORDINATE, same, type Area } from "./grid";

const REFERENCE_URL = document.getElementById("root")?.dataset.referenceUrl;
type LogEntry = { text: string; error: boolean };
type RibbonTab = "home" | "program" | "view" | "file";
type RangeFunction = "sum" | "average";
const HINT_DELAY = 600;
const DEFAULT_SOURCE = "return 0";
const FONT_SIZES = [8, 9, 10, 11, 12, 13, 14, 16, 18, 20, 24, 28, 32, 36, 48, 60, 72];
const INITIAL_CELL: Point = [7, 3];
const INITIAL_VIEW: View = { origin: [1, 1], width: 12, height: 22 };
const NUMERIC = /^[+-]?\d+(?:\.\d+)?(?:\s*\/\s*[+-]?\d+(?:\.\d+)?)?$/;
const coordinateText = ([x, y]: Point) => `(${x}, ${y})`;

function smartInput(text: string, kind: string): InputKind {
  if (kind !== "auto") return kind as InputKind;
  const trimmed = text.trim();
  if (!trimmed) return "empty";
  if (NUMERIC.test(trimmed)) return "number";
  if (trimmed === "true" || trimmed === "false") return "bool";
  return "text";
}

function bounded(value: number, length: number) {
  return Math.min(MAX_COORDINATE - length + 1, Math.max(1, value));
}

function showPoint(view: View, point: Point): View {
  const [x, y] = point;
  const [left, top] = view.origin;
  const [dx, dy] = view.offset ?? [0, 0];
  const moveX = x < left + dx || x >= left + Math.max(1, view.width - 1);
  const moveY = y < top + dy || y >= top + Math.max(1, view.height - 1);
  if (!moveX && !moveY) return view;
  return {
    ...view,
    origin: [moveX ? bounded(x, view.width) : left, moveY ? bounded(y, view.height) : top],
    offset: [moveX ? 0 : dx, moveY ? 0 : dy],
  };
}

function App() {
  const [locale, setLocale] = useState(initialLocale);
  const tr = translate[locale];
  const TYPE_LABEL = { empty: tr("空", "Empty"), number: tr("数值", "Number"), text: tr("文本", "Text"), bool: tr("布尔", "Boolean"), object: tr("对象", "Object"), program: tr("程序", "Program") };
  const RIBBON_TABS = [
    { value: "home", label: tr("开始", "Home") },
    { value: "program", label: tr("程序", "Program") },
    { value: "view", label: tr("视图", "View") },
    { value: "file", label: tr("文件", "File") },
  ] as const;
  const RUN_TRIGGER = { workbook: tr("工作簿", "Workbook"), api: tr("外部接口", "External API"), program: tr("程序等待", "Program wait") };
  const RANGE_FUNCTIONS = { sum: tr("求和", "Sum"), average: tr("平均值", "Average") };
  const defaultSheetName = (id: number) => tr(`工作表 ${id}`, `Sheet ${id}`);
  const [sheetNames, setSheetNames] = useState<Record<number,string>>({});
  const sheetName = (id: number) => sheetNames[id] || defaultSheetName(id);

  function displayCoordinates(list: Coordinates | null, fallback: string) {
    if (!list?.cells.length) return fallback;
    const visible = list.cells.map((point, index) => {
      const from = list.sheet_ids?.[index];
      return from && from !== sheetId ? `${sheetName(from)} #${from} ${coordinateText(point)}` : coordinateText(point);
    }).join(tr("、", ", "));
    return list.remaining ? tr(`${visible} 等 ${list.cells.length + list.remaining} 格`, `${visible} (${list.cells.length + list.remaining} cells total)`) : visible;
  }

  function errorText(error: CoreError) {
    const location = error.location ? tr(`第 ${error.location[0]} 行，第 ${error.location[1]} 列 · `, `Line ${error.location[0]}, column ${error.location[1]} · `) : "";
    return location + errorLabel(error.kind, error.message, tr);
  }
  const [sheets, setSheets] = useState([1]);
  const [sheetId, setSheetId] = useState(1);
  const [sheetToDelete, setSheetToDelete] = useState<number | null>(null);
  const [rename, setRename] = useState<{ id: number; name: string } | null>(null);
  const [fontDraft, setFontDraft] = useState<string | null>(null);
  const fileInput = useRef<HTMLInputElement>(null);
  const browserSavedRevision = useRef<number | undefined>(undefined);
  const [inspectorWidth, setInspectorWidth] = useState(320);
  const [logHeight, setLogHeight] = useState(180);
  const [windowSize, setWindowSize] = useState(() => [window.innerWidth, window.innerHeight]);
  const [selected, setSelected] = useState<Point>(INITIAL_CELL);
  const [view, setView] = useState<View>(INITIAL_VIEW);
  const [areas, setAreas] = useState<Area[]>([]);
  const [picking, setPicking] = useState<{ output: Point; fn: RangeFunction } | null>(null);
  const [exportOpen, setExportOpen] = useState(false);
  const [rowHeights, setRowHeights] = useState<Record<number, Record<number, number>>>({});
  const [columnWidths, setColumnWidths] = useState<Record<number, Record<number, number>>>({});
  const [snapshot, setSnapshot] = useState<{ point: Point; data: Snapshot }>();
  const [drafts, setDrafts] = useState<Record<string, string>>({});
  const [feedback, setFeedback] = useState<LogEntry>();
  const [busy, setBusy] = useState(false);
  const [ready, setReady] = useState(false);
  const [dark, setDark] = useState(false);
  const [panel, setPanel] = useState(() => !window.matchMedia("(max-width: 540px)").matches);
  const [ribbonTab, setRibbonTab] = useState<RibbonTab>("home");
  const [programEditor, setProgramEditor] = useState(false);
  const [logOpen, setLogOpen] = useState(false);
  const [sourceErrors, setSourceErrors] = useState<Record<string, CoreError | undefined>>({});
  const [search, setSearch] = useState(false);
  const [query, setQuery] = useState("");
  const [zoom, setZoom] = useState(100);
  const [positionInput, setPositionInput] = useState(coordinateText(INITIAL_CELL));
  const [cellInput, setCellInput] = useState("");
  const [inputKind, setInputKind] = useState("auto");
  const [edit, setEdit] = useState<{ point: Point; text: string } | null>(null);
  const [sheetLogs, setSheetLogs] = useState<Record<number, LogEntry[]>>({});
  const logs = sheetLogs[sheetId] ?? [];
  const mutating = useRef(false);
  const revision = useRef(0);
  const seenRuns = useRef(new Set<number>());
  const pendingEdit = useRef<Point | null>(null);
  const valueEditor = useRef<HTMLInputElement>(null);
  const coordinateEditor = useRef<HTMLInputElement>(null);
  const current = snapshot && same(snapshot.point, selected) ? snapshot.data.selected : undefined;
  const isProgram = current?.kind === "program";
  const active = current?.status === "running" || current?.status === "waiting";
  const apiOrigin = snapshot?.data.api_origin;
  const sheetCellKey = (point: Point) => `${sheetId}:${cellKey(point)}`;
  const key = sheetCellKey(selected);
  const source = current?.source ?? "";
  const blankProgramValue = isProgram && (!source.trim() || (current.input === "" && current.value === '""'));
  const valueBarReadOnly = isProgram || current?.input === null;
  const valueBarText = blankProgramValue ? "" : valueBarReadOnly ? current?.value ?? "" : cellInput;
  const code = drafts[key] ?? source;
  const changed = code !== source;
  const enabled = ready && !busy;
  const fontSize = current?.colors?.font_size ?? 13;
  const canFormat = enabled && !!current && !picking;
  const historyEnabled = enabled && !programEditor && !picking && !snapshot?.data.history_locked;
  const canUndo = historyEnabled && !!snapshot?.data.can_undo;
  const canRedo = historyEnabled && !!snapshot?.data.can_redo;
  const undoLabel = tr("撤销", "Undo");
  const redoLabel = tr("重做", "Redo");
  const canEditCell = enabled && !picking && !!current && (isProgram || current.input !== null);
  const inspectorLabel = panel ? tr("隐藏检查器", "Hide inspector") : tr("显示检查器", "Show inspector");
  const logLabel = logOpen ? tr("隐藏执行日志", "Hide execution log") : tr("显示执行日志", "Show execution log");

  const maxInspectorWidth = Math.max(180, Math.round(windowSize[0] * 0.8));
  const maxLogHeight = Math.max(90, Math.round(windowSize[1] * 0.55));
  const { origin, width, height } = view;

  useEffect(() => {
    const resize = () => setWindowSize([window.innerWidth, window.innerHeight]);
    window.addEventListener("resize", resize);
    return () => window.removeEventListener("resize", resize);
  }, []);

  const contextualTab = current ? (isProgram ? "program" : "home") : undefined;
  useEffect(() => {
    if (contextualTab && !picking) setRibbonTab(contextualTab);
  }, [contextualTab, selected, picking]);

  useEffect(() => {
    const target = pendingEdit.current;
    if (!target || !current || !same(target, selected) || !enabled) return;
    pendingEdit.current = null;
    if (current.kind === "program") {
      setProgramEditor(true);
    } else if (current.input !== null) {
      setEdit({ point: target, text: current.input });
    }
  }, [current, selected, enabled]);

  function appendLogs(entries: LogEntry[]) {
    setSheetLogs(previous => ({
      ...previous,
      [sheetId]: [...entries, ...(previous[sheetId] ?? [])].slice(0, 100),
    }));
  }

  function report(text: string, error = false, log = false) {
    setFeedback({ text, error });
    if (log) appendLogs([{ text, error }]);
  }

  useEffect(() => {
    dispatch({ action: "initialize", sheet_name: defaultSheetName(1), selected: INITIAL_CELL, ...INITIAL_VIEW }).then(data => {
      if (data.error || !data.selected) throw new Error(data.error ? errorText(data.error) : tr("初始化响应不完整", "Incomplete initialization response"));
      setSnapshot({ point: INITIAL_CELL, data });
      readSheetMetadata(data);
      browserSavedRevision.current = data.revision;
      if (data.sheet_id !== undefined) setSheetId(data.sheet_id);
      setReady(true);
    }).catch(error => setFeedback({ text: String(error), error: true }));
  }, []);

  useEffect(() => {
    if (!ready || busy) return;
    const requestRevision = ++revision.current;
    let polling = false;
    let requested = false;
    let disposed = false;
    let timer: number | undefined;
    let unlisten: (() => void) | undefined;
    async function inspect() {
      if (disposed) return;
      if (polling) { requested = true; return; }
      polling = true;
      try {
        const data = await dispatch({ action: "inspect", selected, origin, width, height }, sheetId);
        if (requestRevision !== revision.current) return;
        if (data.selected) setSnapshot({ point: selected, data });
        readSheetMetadata(data);
        if (data.error) setFeedback({ text: errorText(data.error), error: true });
        const history = data.host_runs ?? [];
        const runs = history.filter(run => !seenRuns.current.has(run.id) && (!run.sheet_id || run.sheet_id === sheetId));
        seenRuns.current = new Set(history.map(run => run.id));
        if (runs.length) {
          const entries = runs.map(run => ({
            text: `#${run.id} · ${RUN_TRIGGER[run.trigger]} · ${coordinateText(run.program)} · ${run.cancelled ? tr("已取消", "Cancelled") : run.error ? errorText(run.error) : tr("已完成", "Completed")}`,
            error: !!run.error,
          }));
          appendLogs(entries);
          const selectedRun = runs.find(run => same(run.program, selected));
          if (selectedRun) {
            setFeedback(entries[runs.indexOf(selectedRun)]);
            setSourceErrors(previous => ({ ...previous, [key]: selectedRun.error ?? undefined }));
          }
        }
      } catch (error) {
        if (requestRevision === revision.current) setFeedback({ text: String(error), error: true });
      } finally {
        polling = false;
        if (requested && !disposed) { requested = false; void inspect(); }
      }
    }
    void inspect();
    if (desktop) {
      void observeRuntime(() => void inspect()).then(stop => {
        if (disposed) stop();
        else { unlisten = stop; void inspect(); }
      }).catch(() => { if (!disposed) timer = window.setInterval(inspect, 500); });
    } else if (nativeWorkflow) timer = window.setInterval(inspect, 500);
    return () => { disposed = true; revision.current++; window.clearInterval(timer); unlisten?.(); };
  }, [ready, busy, selected, origin, width, height, sheetId, key, locale]);

  useEffect(() => {
    setPositionInput(coordinateText(selected));
    setInputKind("auto");
  }, [selected]);
  useEffect(() => {
    setCellInput(current?.input ?? "");
  }, [key, current?.input]);
  useEffect(() => setFontDraft(null), [key, areas]);

  const onViewport = useCallback((width: number, height: number) => {
    setView(old => old.width === width && old.height === height ? old : ({
      width, height, origin: [bounded(old.origin[0], width), bounded(old.origin[1], height)],
      offset: [
        old.origin[0] + width > MAX_COORDINATE ? 0 : old.offset?.[0] ?? 0,
        old.origin[1] + height > MAX_COORDINATE ? 0 : old.offset?.[1] ?? 0,
      ],
    }));
  }, []);

  const onScroll = useCallback((dx: number, dy: number) => {
    if (mutating.current) return;
    setEdit(null);
    setView(old => {
      const x = bounded(old.origin[0] + (old.offset?.[0] ?? 0) + dx, old.width);
      const y = bounded(old.origin[1] + (old.offset?.[1] ?? 0) + dy, old.height);
      const nextOrigin: Point = [Math.floor(x), Math.floor(y)];
      const offset: Point = [x - nextOrigin[0], y - nextOrigin[1]];
      if (same(old.origin, nextOrigin) && same(old.offset ?? [0, 0], offset)) return old;
      return { ...old, origin: same(old.origin, nextOrigin) ? old.origin : nextOrigin, offset };
    });
  }, []);

  async function perform(actions: Action[], target = selected, targetSheet = sheetId) {
    if (!ready || mutating.current) return false;
    mutating.current = true;
    setBusy(true);
    revision.current++;
    try {
      for (const action of actions) {
        if (action.action === "run") report(tr(`正在运行程序 ${coordinateText(target)}…`, `Running program ${coordinateText(target)}…`));
        const data = await dispatch({ ...action, ...showPoint(view, target), selected: target }, targetSheet);
        const keepActiveSheet = targetSheet !== sheetId && data.sheets?.some(sheet => sheet.id === sheetId);
        if (data.selected && !keepActiveSheet) setSnapshot({ point: target, data });
        readSheetMetadata(data);
        if (!keepActiveSheet && data.sheet_id !== undefined && (data.sheet_id !== sheetId || action.action === "new_workbook" || action.action === "import_workbook")) {
          if (action.action === "new_workbook" || action.action === "import_workbook") {
            resetDocumentView();
            browserSavedRevision.current = data.revision;
          }
          selectSheet(data.sheet_id);
        }
        const events = (data.events ?? []).map(event => {
          const from = displayCoordinates(event.triggers, "");
          const prefix = from ? `${from} → ${coordinateText(event.program)}` : tr(`程序 ${coordinateText(event.program)}`, `Program ${coordinateText(event.program)}`);
          return {
            text: `${prefix} · ${event.cancelled ? tr("已取消", "Cancelled") : event.error ? errorText(event.error) : event.changed ? tr("结果更新", "Result updated") : tr("结果未变", "Result unchanged")}`,
            error: !!event.error,
          };
        });
        if (events.length) appendLogs(events);
        if (action.action === "update" || action.action === "run" || action.action === "clear_program" || action.action === "change_kind") {
          setSourceErrors(previous => ({ ...previous, [sheetCellKey(target)]: data.error ?? undefined }));
        }
        if (data.error) {
          report(errorText(data.error), true);
          return false;
        }
        if (action.action === "undo" || action.action === "redo") {
          setEdit(null);
          setCellInput(data.selected.input ?? "");
        }
        if (action.action === "update" || action.action === "create" || action.action === "clear_program" || action.action === "change_kind") {
          setDrafts(previous => {
            const next = { ...previous };
            delete next[sheetCellKey(target)];
            return next;
          });
        }
        const failures = events.filter(event => event.error).length;
        if (failures) report(tr(`${failures} 个工作流节点执行失败，查看执行日志`, `Failed workflow nodes: ${failures}. See the execution log.`), true);
        else if (action.action === "run") report(data.run_id
          ? tr(`运行 #${data.run_id} 已启动`, `Run #${data.run_id} started`)
          : tr(`${coordinateText(target)} 返回 ${data.selected.value || "null"}`, `${coordinateText(target)} returned ${data.selected.value || "null"}`));
        else if (action.action === "set") {
          const updated = tr(`已更新 ${coordinateText(target)}`, `Updated ${coordinateText(target)}`);
          const reran = tr(` · 自动运行 ${events.length} 次`, ` · Auto-runs: ${events.length}`);
          report(events.length ? updated + reran : updated);
        }
        else if (action.action === "set_many") report(tr(`已更新 ${action.edits.length} 格`, `Updated ${action.edits.length} cells`));
        else if (action.action === "clear_program") report(tr(`已移除 ${coordinateText(target)} 的程序，可输入数值或文本`, `Program removed from ${coordinateText(target)}. You can now enter a number or text.`));
        else if (action.action === "change_kind") report(tr(`已将 ${coordinateText(target)} 改为${TYPE_LABEL[data.selected.kind]}`, `Changed ${coordinateText(target)} to ${TYPE_LABEL[data.selected.kind]}`));
        else if (action.action === "set_colors") report(tr(`已更新 ${coordinateText(target)} 的颜色`, `Updated colors for ${coordinateText(target)}`));
        else if (action.action === "set_font_size") report(action.size === null
          ? tr("已恢复默认字号", "Default font size restored")
          : tr(`字号已设为 ${action.size} px`, `Font size set to ${action.size} px`));
        else if (action.action === "rename_sheet") report(tr(`工作表已重命名为「${action.name}」`, `Worksheet renamed to “${action.name}”`));
        else if (action.action === "set_mode") report(action.reactive ? tr("已切换到自动运行", "Switched to auto run") : tr("已切换到手动运行", "Switched to manual run"));
        else if (action.action === "create") report(tr(`已创建程序 ${coordinateText(target)}`, `Created program ${coordinateText(target)}`));
        else if (action.action === "update") report(tr("已保存源码", "Source saved"));
        else if (action.action === "undo") report(tr("已撤销上一步操作", "Last action undone"));
        else if (action.action === "redo") report(tr("已重做上一步操作", "Last action redone"));
        else if (action.action === "cancel_run") report(tr("已请求停止", "Stop requested"));
      }
      return true;
    } catch (error) {
      report(String(error), true, true);
      return false;
    } finally {
      mutating.current = false;
      setBusy(false);
    }
  }

  function readSheetMetadata(data: Snapshot) {
    if (!data.sheets) return;
    setSheets(data.sheets.map(sheet => sheet.id));
    setSheetNames(Object.fromEntries(data.sheets.map(sheet => [sheet.id, sheet.name])));
  }

  function resetDocumentView() {
    setColumnWidths({});
    setRowHeights({});
    setSheetLogs({});
    setDrafts({});
    setSourceErrors({});
    seenRuns.current.clear();
  }

  function selectSheet(id: number) {
    revision.current++;
    pendingEdit.current = null;
    setSheetId(id);
    setSelected([1, 1]);
    setView(old => ({ ...old, origin: [1, 1], offset: [0, 0] }));
    setSnapshot(undefined);
    setAreas([]);
    setPicking(null);
    setEdit(null);
    setProgramEditor(false);
    setRename(null);
  }

  function switchSheet(id: number) {
    if (id === sheetId || mutating.current) return;
    selectSheet(id);
    report(sheetName(id));
  }

  function addSheet() {
    void perform([{ action: "create_sheet", name: defaultSheetName(Math.max(...sheets, 0) + 1) }]);
  }

  function startRename(id = sheetId) {
    setRename({ id, name: sheetName(id) });
  }

  async function renameSheet(event: FormEvent) {
    event.preventDefault();
    const name = rename?.name.trim();
    if (!rename || !name || !enabled) return;
    if (new TextEncoder().encode(name).length > 256) {
      report(tr("工作表名称不能超过 256 字节", "Worksheet names must fit in 256 bytes"), true);
      return;
    }
    if (await perform([{ action: "rename_sheet", name }], selected, rename.id)) setRename(null);
  }

  function setFontSize(size: number | null) {
    if (!canFormat) return;
    setFontDraft(null);
    if (areas.some(area => {
      const [left, top, right, bottom] = bounds(area);
      return (right - left + 1) * (bottom - top + 1) > 100_000;
    })) {
      report(tr("请选中不超过 100,000 个单元格的范围", "Select a range of up to 100,000 cells"), true);
      return;
    }
    void perform([{ action: "set_font_size", size, areas: areas.map(bounds) }]);
  }

  function commitFontSize() {
    if (fontDraft === null) return;
    setFontDraft(null);
    const size = Number(fontDraft.trim());
    if (!/^\d+$/.test(fontDraft.trim()) || size < 8 || size > 72) {
      report(tr("字号须为 8–72 的整数", "Enter a whole font size from 8 to 72"), true);
      return;
    }
    setFontSize(size);
  }

  function removeSheet() {
    if (sheetToDelete === null || sheets.length < 2 || !enabled) return;
    setSheetToDelete(null);
    if (rename?.id === sheetToDelete) setRename(null);
    void perform([{ action: "delete_sheet" }], selected, sheetToDelete);
  }

  function confirmReplace() {
    const saved = desktop ? snapshot?.data.saved === true :
      snapshot?.data.revision !== undefined && snapshot.data.revision === browserSavedRevision.current;
    return saved || window.confirm(tr(
      "新建或打开工作簿会替换当前内容。确认继续？",
      "This will replace the current workbook. Continue?",
    ));
  }

  function newWorkbook() {
    if (confirmReplace()) void perform([{ action: "new_workbook", name: defaultSheetName(1) }]);
  }

  async function workbookFile(operation: "open" | "save" | "save_as") {
    if (!ready || mutating.current) return;
    if (operation === "open" && !confirmReplace()) return;
    if (!desktop && operation === "open") {
      fileInput.current?.click();
      return;
    }
    mutating.current = true;
    setBusy(true);
    try {
      if (desktop) {
        const result = await nativeFile(operation);
        if (result.cancelled) return;
        if (result.sheet_id !== undefined) {
          resetDocumentView();
          selectSheet(result.sheet_id);
          const data = await dispatch({ action: "inspect", selected: [1,1], ...INITIAL_VIEW }, result.sheet_id);
          readSheetMetadata(data);
        }
      } else {
        const data = await dispatch({ action: "export_workbook", selected, ...view }, sheetId);
        if (data.error || data.contents === undefined) throw new Error(data.error ? errorText(data.error) : "Missing workbook data");
        const url = URL.createObjectURL(new Blob([data.contents], { type: "application/json" }));
        const download = document.createElement("a");
        download.href = url;
        download.download = "Workbook.lattice.json";
        download.click();
        browserSavedRevision.current = data.revision;
        window.setTimeout(() => URL.revokeObjectURL(url), 1_000);
      }
      report(operation === "open" ? tr("已打开工作簿", "Workbook opened") : tr("已保存工作簿", "Workbook saved"));
    } catch (error) {
      report(String(error), true, true);
    } finally {
      mutating.current = false;
      setBusy(false);
    }
  }

  useEffect(() => {
    if (!ready || busy || !snapshot?.data.queued_programs || snapshot.data.schedule_paused) return;
    const timer = window.setTimeout(() => void perform([{ action: "schedule_wave" }]), 15);
    return () => window.clearTimeout(timer);
  }, [ready, busy, snapshot, sheetId]);

  function openProgramEditor() {
    setProgramEditor(true);
  }

  function closeProgramEditor() {
    setProgramEditor(false);
    requestAnimationFrame(() => document.getElementById("grid")?.focus());
  }

  function choose(point: Point, extend = false, multiple = false, reveal = true) {
    if (!enabled) return;
    pendingEdit.current = null;
    setEdit(null);
    if (extend) {
      setAreas(previous => {
        const last = previous.at(-1);
        return [...previous.slice(0, -1), [last?.[0] ?? (picking ? point : selected), point]];
      });
    } else if (multiple) {
      setAreas(previous => {
        const items: Area[] = previous.length || picking ? previous : [[selected, selected]];
        const index = items.findIndex(([start, end]) => same(start, point) && same(end, point));
        return index >= 0 ? items.filter((_, i) => index !== i) : [...items, [point, point]];
      });
    } else {
      setAreas(picking ? [[point, point]] : []);
    }
    setSelected(point);
    if (reveal) setView(old => showPoint(old, point));
  }

  function chooseRange(area: Area, multiple: boolean) {
    pendingEdit.current = null;
    setEdit(null);
    setAreas(previous => multiple
      ? [...(previous.length || picking ? previous : [[selected, selected] as Area]), area]
      : [area]);
    setSelected(area[1]);
  }

  function selectHeader(axis: "row" | "column", index: number, multiple: boolean) {
    const point: Point = axis === "column" ? [index, view.origin[1]] : [view.origin[0], index];
    const area: Area = axis === "column"
      ? [[index, 1], [index, MAX_COORDINATE]]
      : [[1, index], [MAX_COORDINATE, index]];
    setEdit(null);
    pendingEdit.current = null;
    setAreas(previous => multiple ? [...previous, area] : [area]);
    setSelected(point);
    report(axis === "column" ? tr(`已选中第 ${index} 列`, `Selected column ${index}`) : tr(`已选中第 ${index} 行`, `Selected row ${index}`));
  }

  function setColumnWidth(column: number, width: number) {
    setColumnWidths(previous => ({
      ...previous,
      [sheetId]: { ...previous[sheetId], [column]: width },
    }));
  }

  function setRowHeight(row: number, height?: number) {
    setRowHeights(previous => {
      const sizes = { ...previous[sheetId] };
      if (height === undefined) delete sizes[row];
      else sizes[row] = height;
      return { ...previous, [sheetId]: sizes };
    });
  }

  function editPoint(point: Point) {
    if (!enabled || picking) return;
    if (!same(point, selected) || !current) {
      setSelected(point);
      setView(old => showPoint(old, point));
      pendingEdit.current = point;
      return;
    }
    if (isProgram) {
      openProgramEditor();
    } else if (current.input !== null) {
      setView(old => showPoint(old, point));
      setEdit({ point, text: current.input });
    }
  }

  function saveValue(text: string, kind: string, point = selected) {
    const resolved = smartInput(text, kind);
    void perform([{ action: "set", kind: resolved, text }], point);
  }

  function pasteCells(text: string) {
    if (!enabled || picking) return;
    const rows = text.replace(/\r\n?/g, "\n").replace(/\n$/, "").split("\n");
    const edits: { cell: Point; kind: InputKind; text: string }[] = [];
    for (const [dy, row] of rows.entries()) {
      for (const [dx, value] of row.split("\t").entries()) {
        const cell: Point = [selected[0] + dx, selected[1] + dy];
        if (edits.length >= 100000 || cell.some(n => n > MAX_COORDINATE)) {
          report(tr("粘贴范围超出限制", "Paste range exceeds workbook limits"),true);
          return;
        }
        edits.push({cell, kind:smartInput(value,"auto"), text:value});
      }
    }
    void perform([{action:"set_many", edits}]);
  }

  function saveCode() {
    if (isProgram && changed && !active) void perform([{ action: "update", source: code }]);
  }

  function runCode() {
    if (active) return;
    if (!isProgram) return;
    void perform(changed ? [{ action: "update", source: code }, { action: "run" }] : [{ action: "run" }]);
  }

  async function createProgram() {
    if (current?.kind !== "empty") return;
    if (await perform([{ action: "create", source: DEFAULT_SOURCE }])) openProgramEditor();
  }

  function pickFunction(fn: RangeFunction) {
    if (!enabled) return;
    if (current?.kind !== "empty") {
      report(tr("请先选择一个空单元格存放结果", "Select an empty cell for the result first"), true);
      return;
    }
    setPicking({ output: selected, fn });
    setAreas([]);
    report(tr(`在 ${coordinateText(selected)} 插入${RANGE_FUNCTIONS[fn]}，请框选输入范围`, `Select the input range for ${RANGE_FUNCTIONS[fn]} at ${coordinateText(selected)}`));
    document.getElementById("grid")?.focus();
  }

  function finishFunction() {
    if (!picking || !areas.length || !enabled) return;
    const { output, fn } = picking;
    const ranges = areas.map(bounds);
    if (ranges.some(([x1, y1, x2, y2]) => output[0] >= x1 && output[0] <= x2 && output[1] >= y1 && output[1] <= y2)) {
      report(tr("输入范围不能包含结果格", "The input range cannot include the result cell"), true);
      return;
    }
    const total = ranges.reduce((count, [x1, y1, x2, y2]) => count + (x2 - x1 + 1) * (y2 - y1 + 1), 0);
    if (total > 100_000) {
      report(tr("函数需要有限范围，请框选 100,000 格以内的输入", "Select an input range of no more than 100,000 cells"), true);
      return;
    }
    const argumentsText = ranges.map(([x1, y1, x2, y2]) => {
      const start = `[${x1}, ${y1}]`;
      return x1 === x2 && y1 === y2 ? start : `{${start}, [${x2}, ${y2}]}`;
    }).join(", ");
    setPicking(null);
    setAreas([]);
    setSelected(output);
    setView(old => showPoint(old, output));
    void perform([{ action: "create", source: `targets = grid.select(${argumentsText})\nreturn math.${fn}(targets.values())` },
      { action: "set_mode", reactive: true }], output);
  }

  function cancel() {
    if (edit) setEdit(null);
    if (picking) {
      setSelected(picking.output);
      setView(old => showPoint(old, picking.output));
      setPicking(null);
      setAreas([]);
      report(tr("已取消插入函数", "Function insertion canceled"));
    }
  }

  function clearProgram() {
    if (enabled && isProgram && !active && !picking) void perform([{ action: "clear_program" }]);
  }

  function changeColor(key: "background" | "foreground", value: string | null) {
    void perform([{ action: "set_colors", colors: { background: null, foreground: null, ...current?.colors, [key]: value } }]);
  }

  function explainProgramResult() {
    if (isProgram) report(tr("这是程序的返回值。双击单元格或按 F2 修改代码，选择「移除程序」可改为普通单元格。", "This is the program result. Double-click the cell or press F2 to edit its code. Choose Remove Program to convert it to a regular cell."));
  }

  function jump(event: FormEvent) {
    event.preventDefault();
    const coordinates = /^\s*\(?\s*(\d+)\s*[,，]\s*(\d+)\s*\)?\s*$/.exec(positionInput);
    if (!coordinates) { report(tr("请输入两项正整数坐标，例如 (7, 3)", "Enter two positive integer coordinates, such as (7, 3)"), true); return; }
    const point = [Number(coordinates[1]), Number(coordinates[2])] as Point;
    if (point.some(axis => axis < 1 || axis > MAX_COORDINATE)) { report(tr("坐标超出范围", "Coordinates out of range"), true); return; }
    if (!enabled) return;
    choose(point);
    report(tr(`已定位到 ${coordinateText(point)}`, `Jumped to ${coordinateText(point)}`));
    document.getElementById("grid")?.focus();
  }

  useEffect(() => {
    function shortcuts(event: KeyboardEvent) {
      const inDialog = event.composedPath().some(node => node instanceof HTMLElement && node.getAttribute("role") === "dialog");
      if (event.defaultPrevented || inDialog) return;
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "k") {
        event.preventDefault();
        setQuery("");
        setSearch(true);
      } else if (event.key === "Escape" && programEditor && !search) {
        event.preventDefault();
        closeProgramEditor();
      } else if (event.key === "Escape" && picking) {
        setSelected(picking.output);
        setView(old => showPoint(old, picking.output));
        setPicking(null);
        setAreas([]);
        setFeedback({ text: tr("已取消插入函数", "Function insertion canceled"), error: false });
      }
    }
    window.addEventListener("keydown", shortcuts);
    return () => window.removeEventListener("keydown", shortcuts);
  }, [picking, programEditor, search, locale]);

  useEffect(() => {
    function historyShortcut(event: KeyboardEvent) {
      if (event.defaultPrevented || event.altKey || !(event.ctrlKey || event.metaKey)) return;
      const key = event.key.toLowerCase();
      const redo = (key === "z" && event.shiftKey) || (key === "y" && event.ctrlKey && !event.shiftKey);
      if (key !== "z" && !redo) return;
      if (search || programEditor || event.composedPath().some(node => node instanceof HTMLElement &&
        (node.isContentEditable || node.matches("input:not([readonly]), textarea:not([readonly]), [role=dialog]")))) return;
      event.preventDefault();
      if (redo ? canRedo : canUndo) void perform([{ action: redo ? "redo" : "undo" }]);
    }
    window.addEventListener("keydown", historyShortcut);
    return () => window.removeEventListener("keydown", historyShortcut);
  });

  const commands = [
    { title: undoLabel, category: tr("开始", "Home"), keywords: "undo 撤回 ctrl+z", run: () => perform([{ action: "undo" }]), disabled: !canUndo },
    { title: redoLabel, category: tr("开始", "Home"), keywords: "redo 恢复 ctrl+y", run: () => perform([{ action: "redo" }]), disabled: !canRedo },
    { title: tr("新建工作簿", "New workbook"), category: tr("文件", "File"), keywords: "new workbook", run: newWorkbook, disabled: !enabled },
    { title: tr("打开工作簿", "Open workbook"), category: tr("文件", "File"), keywords: "open SQLite lattice", run: () => workbookFile("open"), disabled: !enabled },
    { title: tr("保存工作簿", "Save workbook"), category: tr("文件", "File"), keywords: "save SQLite lattice", run: () => workbookFile("save"), disabled: !enabled },
    { title: tr("工作簿另存为", "Save workbook as"), category: tr("文件", "File"), keywords: "save as SQLite lattice", run: () => workbookFile("save_as"), disabled: !enabled },
    { title: tr("新建工作表", "New worksheet"), category: tr("文件", "File"), keywords: "sheet tab", run: addSheet, disabled: !enabled },
    { title: tr("重命名工作表", "Rename worksheet"), category: tr("文件", "File"), keywords: "sheet rename", run: () => { setProgramEditor(false); startRename(); }, disabled: !enabled },
    { title: tr("删除当前工作表", "Delete current worksheet"), category: tr("文件", "File"), keywords: "sheet delete", run: () => setSheetToDelete(sheetId), disabled: !enabled || sheets.length < 2 },
    { title: tr("复制工作表", "Duplicate worksheet"), category: tr("文件", "File"), keywords: "sheet copy clone", run: () => perform([{action:"copy_sheet",name:tr(`${sheetName(sheetId)} 副本`,`${sheetName(sheetId)} copy`)}]), disabled: !enabled },
    { title: tr("工作表向前移动", "Move worksheet left"), category: tr("文件", "File"), keywords: "sheet order", run: () => perform([{action:"move_sheet",index:sheets.indexOf(sheetId)-1}]), disabled: !enabled || sheets.indexOf(sheetId) <= 0 },
    { title: tr("工作表向后移动", "Move worksheet right"), category: tr("文件", "File"), keywords: "sheet order", run: () => perform([{action:"move_sheet",index:sheets.indexOf(sheetId)+1}]), disabled: !enabled || sheets.indexOf(sheetId) >= sheets.length-1 },
    { title: tr("停止程序", "Stop Program"), category: tr("程序", "Program"), keywords: "cancel stop", run: () => perform([{action:"cancel_run"}]), disabled: !enabled || (!active && current?.status !== "queued") },
    { title: snapshot?.data.schedule_paused ? tr("继续自动计算", "Resume automatic calculation") : tr("暂停自动计算", "Pause automatic calculation"), category: tr("程序", "Program"), keywords: "pause resume queue", run: () => perform([{action:"set_schedule_paused",paused:!snapshot?.data.schedule_paused}]), disabled: !enabled },
    { title: tr("新建程序", "New Program"), category: tr("程序", "Program"), keywords: "新建 编程", run: createProgram, disabled: programEditor || !enabled || current?.kind !== "empty" },
    { title: tr("编辑程序", "Edit Program"), category: tr("程序", "Program"), keywords: "code 全屏 编程 代码 源码", run: openProgramEditor, disabled: programEditor || !enabled || !isProgram },
    { title: tr("运行程序", "Run Program"), category: tr("程序", "Program"), keywords: "run execute 执行 计算", run: runCode, disabled: !enabled || !isProgram || active },
    { title: tr("保存源码", "Save source"), category: tr("程序", "Program"), keywords: "code commit 保存 源代码", run: saveCode, disabled: !enabled || !changed },
    { title: tr("选区求和", "Sum a range"), category: tr("开始", "Home"), keywords: "sum math.sum 合计 总和 加法", run: () => pickFunction("sum"), disabled: programEditor || !enabled },
    { title: tr("选区平均值", "Average a range"), category: tr("开始", "Home"), keywords: "average 平均 均值 函数", run: () => pickFunction("average"), disabled: programEditor || !enabled },
    { title: tr("导出为 PDF", "Export as PDF"), category: tr("文件", "File"), keywords: "pdf 打印 页面 工作表", run: () => setExportOpen(true), disabled: programEditor || !enabled },
    { title: tr("移除程序", "Remove Program"), category: tr("程序", "Program"), keywords: "删除 清除 转换 普通单元格", run: clearProgram, disabled: programEditor || !enabled || !isProgram || active || !!picking },
    { title: tr("编辑单元格", "Edit cell"), category: tr("开始", "Home"), keywords: "cell 输入 修改 数值 文本", run: () => editPoint(selected), disabled: programEditor || !canEditCell },
    { title: tr("跳转到坐标", "Go to coordinates"), category: tr("开始", "Home"), keywords: "goto x y 位置 定位", run: () => coordinateEditor.current?.focus(), disabled: programEditor || !enabled },
    { title: logLabel, category: tr("程序", "Program"), keywords: "log 失败 输出 错误", run: () => setLogOpen(value => !value) },
    { title: tr("切换主题", "Switch theme"), category: tr("视图", "View"), keywords: "theme 浅色 深色 暗色", run: () => setDark(value => !value) },
    { title: inspectorLabel, category: tr("视图", "View"), keywords: "inspector 面板 属性", run: () => setPanel(value => !value), disabled: programEditor },
    { title: tr("返回工作表", "Back to worksheet"), category: tr("程序", "Program"), keywords: "close 关闭编辑器", run: closeProgramEditor, disabled: !programEditor },
  ].filter(command => `${command.title} ${command.category} ${command.keywords}`.toLowerCase().includes(query.trim().toLowerCase()));

  const inspectorValue = current?.input && (!isProgram || current.has_result)
    ? current.input : current?.value || "—";
  const status = current?.status;
  const waiting = current?.run?.waiting;
  const statusText = status === "waiting"
    ? waiting?.kind === "program" && waiting.cell ? tr(`等待 ${coordinateText(waiting.cell)}`, `Waiting for ${coordinateText(waiting.cell)}`) : tr("等待 HTTP 响应", "Waiting for HTTP response")
    : status === "running" ? tr("运行中", "Running")
    : status === "failed" ? tr("执行失败", "Failed")
    : status === "pending" ? tr("等待运行", "Pending")
    : status === "queued" ? tr("已排队", "Queued")
    : status === "cancelled" ? tr("已取消", "Cancelled")
    : current?.has_result ? tr("成功", "Succeeded") : tr("未运行", "Idle");

  async function copyEndpoint() {
    if (!apiOrigin) return;
    const path = `${apiOrigin}/api/v1/programs/${selected[0]}/${selected[1]}/runs`;
    try {
      await navigator.clipboard.writeText(path);
      report(tr("已复制程序接口地址", "Program endpoint copied"));
    } catch {
      report(path);
    }
  }
  useEffect(() => {
    document.documentElement.lang = locale;
    document.title = tr("Lattice · 工作簿", "Lattice · Workbook");
    try { localStorage.setItem("lattice.locale", locale); } catch { /* Continue without persistence. */ }
  }, [locale, tr]);

  function changeLocale(next: Locale) {
    setLocale(next);
    setFeedback(undefined);
  }

  const calculationPaused = snapshot?.data.schedule_paused === true;
  const calculationLabel = calculationPaused ? tr("继续计算", "Resume calculation") : tr("暂停计算", "Pause calculation");
  const runLabel = tr("运行", "Run");
  const visibleFeedback = feedback ?? { text: ready ? tr("就绪", "Ready") : tr("正在加载 Virel 内核…", "Loading the Virel engine…"), error: false };
  return <LocaleContext.Provider value={locale}><FluentProvider theme={dark ? webDarkTheme : webLightTheme}>
    <div className="app" data-theme={dark ? "dark" : "light"}>
    <header className="top">
      <div className="identity"><Table16Regular className="app-mark" aria-hidden="true"/><strong>Lattice</strong><span className="divider"/><span className="document-name">{tr("工作簿", "Workbook")}</span></div>
      <Tooltip content={tr("Ctrl 或 ⌘ + K", "Ctrl or ⌘ + K")} relationship="description" showDelay={HINT_DELAY}>
        <Button size="small" className="search-trigger" icon={<Search16Regular/>} onClick={() => { setQuery(""); setSearch(true); }}>{tr("搜索功能", "Find commands")}</Button>
      </Tooltip>
      <div className="top-actions">
        <div className="language-control">
          <Globe16Regular aria-hidden="true"/>
          <Select className="locale-select" size="small" aria-label={tr("界面语言", "Interface language")} value={locale}
          onChange={(_, data) => changeLocale(data.value === "en" ? "en" : "zh-CN")}>
          <option value="zh-CN" lang="zh-CN">简体中文</option>
          <option value="en" lang="en">English</option>
          </Select>
        </div>
        {!programEditor && <Tooltip content={inspectorLabel} relationship="label" showDelay={HINT_DELAY}>
          <Button size="small" appearance="subtle" icon={<PanelRight16Regular/>} aria-expanded={panel}
            aria-controls="inspector" onClick={() => setPanel(value => !value)}/>
        </Tooltip>}
        <Tooltip content={logLabel} relationship="label" showDelay={HINT_DELAY}>
          <Button size="small" appearance="subtle" icon={<DocumentBulletList16Regular/>} aria-expanded={logOpen}
            aria-controls="execution-log" onClick={() => setLogOpen(value => !value)}/>
        </Tooltip>
        {REFERENCE_URL && <Button as="a" size="small" appearance="subtle" icon={<BookOpen16Regular/>}
          href={locale === "en" ? `${REFERENCE_URL}en.html` : REFERENCE_URL} target="_blank" rel="noopener">{tr("Virel 文档", "Virel reference")}</Button>}
      </div>
    </header>
    <div className="sheet-view" hidden={programEditor}>
    {!programEditor && <div className="ribbon" aria-label={tr("功能区", "Ribbon")}>
      <div className="ribbon-tab-bar">
        <div className="ribbon-history-controls" role="group" aria-label={tr("编辑历史", "Edit history")}>
          <Tooltip content={`${undoLabel} (Ctrl+Z / ⌘Z)`} relationship="description" showDelay={HINT_DELAY}>
            <Button size="small" appearance="subtle" icon={<ArrowUndo16Regular/>} aria-label={undoLabel}
              aria-keyshortcuts="Control+Z Meta+Z" disabled={!canUndo} onClick={() => void perform([{ action: "undo" }])}/>
          </Tooltip>
          <Tooltip content={`${redoLabel} (Ctrl+Y / ⌘⇧Z)`} relationship="description" showDelay={HINT_DELAY}>
            <Button size="small" appearance="subtle" icon={<ArrowRedo16Regular/>} aria-label={redoLabel}
              aria-keyshortcuts="Control+Y Control+Shift+Z Meta+Shift+Z" disabled={!canRedo} onClick={() => void perform([{ action: "redo" }])}/>
          </Tooltip>
        </div>
        <TabList className="ribbon-tabs" size="small" selectedValue={ribbonTab} aria-label={tr("功能区选项卡", "Ribbon tabs")}
          onTabSelect={(_, data) => setRibbonTab(data.value as RibbonTab)}>
          {RIBBON_TABS.map(({ value, label }) => <Tab key={value} id={`ribbon-tab-${value}`}
            aria-controls={`ribbon-${value}`} value={value}>{label}</Tab>)}
        </TabList>
        <div className="ribbon-run-controls" role="group" aria-label={tr("运行控制", "Run controls")}>
          <Tooltip content={runLabel} relationship="description" showDelay={HINT_DELAY}>
            <Button className="quick-run" size="small" appearance="subtle" icon={<Play16Filled/>}
              aria-label={runLabel} disabled={!enabled || !isProgram || active} onClick={runCode}/>
          </Tooltip>
          <Tooltip content={calculationLabel} relationship="description" showDelay={HINT_DELAY}>
            <Button className="quick-pause" size="small" appearance="subtle"
              icon={calculationPaused ? <PlayCircle16Regular/> : <Pause16Filled/>}
              aria-label={calculationLabel} data-paused={calculationPaused} disabled={!enabled}
              onClick={() => void perform([{ action: "set_schedule_paused", paused: !calculationPaused }])}/>
          </Tooltip>
        </div>
      </div>
      <div id="ribbon-home" role="tabpanel" aria-labelledby="ribbon-tab-home" hidden={ribbonTab !== "home"}>
        <Toolbar className="toolbar" size="small" aria-label={tr("开始命令", "Home commands")}>
          <ToolbarButton icon={<Edit16Regular/>} disabled={!canEditCell}
            onClick={() => editPoint(selected)}>{tr("编辑单元格", "Edit cell")}</ToolbarButton>
          <CellColorMenu colors={current?.colors} disabled={!enabled || !current || !!picking}
            onSelect={changeColor}/>
          <div className="font-size-control" role="group" aria-label={tr("字号", "Font size")}>
            <TextFontSize16Regular aria-hidden="true"/>
            <Input size="small" inputMode="numeric" aria-label={tr("字体大小", "Font size")}
              title={tr("字号（8–72 px）", "Font size (8–72 px)")} value={fontDraft ?? String(fontSize)} disabled={!canFormat}
              onFocus={event => event.currentTarget.select()}
              onChange={(_, data) => setFontDraft(data.value)} onBlur={commitFontSize}
              onKeyDown={event => {
                if (event.key === "Enter") {
                  event.preventDefault();
                  event.currentTarget.blur();
                } else if (event.key === "Escape") {
                  event.stopPropagation();
                  setFontDraft(null);
                }
              }}/>
            <Menu>
              <MenuTrigger disableButtonEnhancement>
                <Button size="small" appearance="subtle" icon={<ChevronDown16Regular/>} disabled={!canFormat}
                  aria-label={tr("选择字号", "Choose font size")}/>
              </MenuTrigger>
              <MenuPopover className="font-size-menu"><MenuList>
                <MenuItem onClick={() => setFontSize(null)}>{tr("默认（13 px）", "Default (13 px)")}</MenuItem>
                {FONT_SIZES.map(size => <MenuItem key={size} onClick={() => setFontSize(size)}>{size}</MenuItem>)}
              </MenuList></MenuPopover>
            </Menu>
          </div>
          <Select size="small" aria-label={tr("修改当前单元格类型", "Change current cell type")} value={current?.kind ?? "empty"}
            disabled={!enabled || !current || active || !!picking}
            onChange={(_, data) => {
              if (data.value === "program") void createProgram();
              else void perform([{ action: "change_kind", kind: data.value as InputKind }]);
            }}>
            <option value="empty">{tr("类型：空", "Type: Empty")}</option>
            <option value="number">{tr("类型：数值", "Type: Number")}</option>
            <option value="text">{tr("类型：文本", "Type: Text")}</option>
            <option value="bool">{tr("类型：布尔", "Type: Boolean")}</option>
            {current?.kind === "object" && <option value="object" disabled>{tr("类型：对象", "Type: Object")}</option>}
            <option value="program" disabled={current?.kind !== "empty" && !isProgram}>{tr("类型：程序", "Type: Program")}</option>
          </Select>
          <ToolbarDivider/>
          <Tooltip content={tr("先选结果单元格，再选择求和范围", "Select an empty result cell, then choose the range to sum")} relationship="description" showDelay={HINT_DELAY}>
            <ToolbarButton icon={<span className="symbol" aria-hidden="true">∑</span>} disabled={!enabled} onClick={() => pickFunction("sum")}>{tr("求和", "Sum")}</ToolbarButton>
          </Tooltip>
          <Menu>
            <MenuTrigger disableButtonEnhancement>
              <ToolbarButton icon={<ChevronDown16Regular/>} disabled={!enabled}>{tr("函数", "Functions")}</ToolbarButton>
            </MenuTrigger>
            <MenuPopover><MenuList>
              <MenuItem onClick={() => pickFunction("sum")}>{tr("求和", "Sum")}</MenuItem>
              <MenuItem onClick={() => pickFunction("average")}>{tr("平均值", "Average")}</MenuItem>
            </MenuList></MenuPopover>
          </Menu>
        </Toolbar>
      </div>
      <div id="ribbon-program" role="tabpanel" aria-labelledby="ribbon-tab-program" hidden={ribbonTab !== "program"}>
        <Toolbar className="toolbar" size="small" aria-label={tr("程序命令", "Program commands")}>
          <ToolbarButton icon={<Add16Regular/>} disabled={!enabled || current?.kind !== "empty"} onClick={() => void createProgram()}>{tr("新建", "New")}</ToolbarButton>
          <Tooltip content={tr("双击程序单元格或按 F2 也可打开", "Double-click a program cell or press F2 to open the editor")} relationship="description" showDelay={HINT_DELAY}>
            <ToolbarButton icon={<Code16Regular/>} disabled={!enabled || !isProgram} onClick={openProgramEditor}>{tr("打开编辑器", "Open editor")}</ToolbarButton>
          </Tooltip>
          <ToolbarButton icon={<Delete16Regular/>} disabled={!enabled || !isProgram || active || !!picking}
            onClick={clearProgram}>{tr("移除程序", "Remove Program")}</ToolbarButton>
          <ToolbarButton icon={<Stop16Regular/>} disabled={!enabled || (!active && current?.status !== "queued")} onClick={() => void perform([{action:"cancel_run"}])}>{tr("停止", "Stop")}</ToolbarButton>
          <ToolbarDivider/>
          <ToolbarButton icon={<DocumentBulletList16Regular/>} aria-expanded={logOpen} aria-controls="execution-log"
            onClick={() => setLogOpen(value => !value)}>{tr("执行日志", "Execution log")}</ToolbarButton>
        </Toolbar>
      </div>
      <div id="ribbon-view" role="tabpanel" aria-labelledby="ribbon-tab-view" hidden={ribbonTab !== "view"}>
        <Toolbar className="toolbar" size="small" aria-label={tr("视图命令", "View commands")}>
          <ToolbarButton icon={<PanelRight16Regular/>} aria-expanded={panel} onClick={() => setPanel(value => !value)}>{inspectorLabel}</ToolbarButton>
          <ToolbarButton icon={dark ? <WeatherSunny16Regular/> : <WeatherMoon16Regular/>} onClick={() => setDark(value => !value)}>{dark ? tr("浅色主题", "Light theme") : tr("深色主题", "Dark theme")}</ToolbarButton>
          <ToolbarDivider/>
          <ToolbarButton icon={<ZoomFit16Regular/>} onClick={() => setZoom(100)}>{tr("重置缩放", "Reset zoom")}</ToolbarButton>
        </Toolbar>
      </div>
      <div id="ribbon-file" role="tabpanel" aria-labelledby="ribbon-tab-file" hidden={ribbonTab !== "file"}>
        <Toolbar className="toolbar" size="small" aria-label={tr("文件命令", "File commands")}>
          <ToolbarButton icon={<DocumentAdd16Regular/>} disabled={!enabled} onClick={newWorkbook}>{tr("新建工作簿", "New workbook")}</ToolbarButton>
          <ToolbarButton icon={<FolderOpen16Regular/>} disabled={!enabled} onClick={() => void workbookFile("open")}>{tr("打开", "Open")}</ToolbarButton>
          <ToolbarButton icon={<Save16Regular/>} disabled={!enabled} onClick={() => void workbookFile("save")}>{tr("保存", "Save")}</ToolbarButton>
          <ToolbarButton icon={<SaveMultiple16Regular/>} disabled={!enabled} onClick={() => void workbookFile("save_as")}>{tr("另存为", "Save as")}</ToolbarButton>
          <ToolbarDivider/>
          <ToolbarButton icon={<DocumentPdf16Regular/>} disabled={!enabled} onClick={() => setExportOpen(true)}>{tr("导出为 PDF", "Export as PDF")}</ToolbarButton>
        </Toolbar>
      </div>
    </div>}
    <div className="formula">
      <form className="coordinate-form" onSubmit={jump}>
        <Tooltip content={tr("输入列、行坐标后按 Enter 跳转", "Enter column and row coordinates, then press Enter")} relationship="description" showDelay={HINT_DELAY}>
          <Input size="small" className="coordinate" ref={coordinateEditor} aria-label={tr("跳转到坐标", "Go to coordinates")} onFocus={event => event.target.select()} value={positionInput} onChange={(_, data) => setPositionInput(data.value)}/>
        </Tooltip>
        <Button size="small" type="submit" disabled={!enabled}>{tr("定位", "Go")}</Button>
      </form>
      <form className="value-form" onSubmit={event => { event.preventDefault(); if (isProgram) explainProgramResult(); else if (enabled && !picking && current && current.input !== null) saveValue(cellInput, inputKind); }}>
        <Select size="small" aria-label={tr("单元格类型", "Cell type")} icon={<ChevronDown16Regular/>} disabled={!enabled || isProgram || current?.input === null} value={inputKind} onChange={(_, data) => setInputKind(data.value)}>
          <option value="auto">{tr("自动", "Auto")}</option><option value="number">{tr("数值", "Number")}</option><option value="text">{tr("文本", "Text")}</option><option value="bool">{tr("布尔", "Boolean")}</option><option value="empty">{tr("清空", "Clear")}</option>
        </Select>
        <Input size="small" className="cell-value" ref={valueEditor} aria-label={tr("单元格内容", "Cell contents")} disabled={!enabled || !!picking} readOnly={valueBarReadOnly} onFocus={explainProgramResult} onClick={explainProgramResult} title={isProgram ? tr("程序返回值，按 F2 编辑代码", "Program result. Press F2 to edit its code.") : undefined} placeholder={tr("输入数值或文本", "Enter a number or text")} value={valueBarText} onChange={(_, data) => setCellInput(data.value)}/>
        <Tooltip content={tr("保存单元格", "Save cell")} relationship="label" showDelay={HINT_DELAY}>
          <Button size="small" appearance="subtle" type="submit" icon={<Checkmark16Regular/>} disabled={!enabled || isProgram || !current || current.input === null || !!picking}/>
        </Tooltip>
      </form>
    </div>
    {picking && <div className="function-pick">
      <span>{coordinateText(picking.output)} · {RANGE_FUNCTIONS[picking.fn]} {tr("· 选择输入范围", "· Select input range")}</span>
      <Button size="small" appearance="primary" disabled={!areas.length || !enabled} onClick={finishFunction}>{tr("确认范围", "Confirm range")}</Button>
      <Button size="small" onClick={cancel}>{tr("取消", "Cancel")}</Button>
    </div>}
    <div className="body">
      <main className="workspace" aria-label={sheetName(sheetId)}>
        <Grid key={sheetId} {...{ view, selected, areas, dark, zoom, edit, onViewport, onScroll }}
          cells={snapshot?.data.cells ?? []} rowFontSizes={snapshot?.data.row_font_sizes} onPaste={pasteCells} disabled={!enabled} picking={!!picking} onSelect={choose} onRange={chooseRange} onEdit={editPoint}
          columnWidths={columnWidths[sheetId]} onColumnWidth={setColumnWidth} rowHeights={rowHeights[sheetId]} onRowHeight={setRowHeight} onHeader={selectHeader}
          onConfirmRange={finishFunction} onDelete={clearProgram}
          onEnter={text => { if (edit) saveValue(text, "auto", edit.point); setEdit(null); document.getElementById("grid")?.focus(); }} onCancel={cancel}/>
        <div className="sheet-strip">
          <TabList className="sheet-tabs" size="small" selectedValue={sheetId} aria-label={tr("工作表", "Worksheet")}
            onTabSelect={(_, data) => switchSheet(data.value as number)}>
            {sheets.map(id => <Menu key={id} openOnContext hasIcons positioning="above-start">
              <MenuTrigger>
                <Tab value={id} disabled={busy} aria-haspopup="menu"
                  title={tr(`工作表 ID ${id} · 右键打开菜单`, `Worksheet ID ${id} · Right-click for options`)}
                  onKeyDown={event => {
                    if (event.key !== "ContextMenu" && !(event.shiftKey && event.key === "F10")) return;
                    event.preventDefault();
                    const tab = event.currentTarget;
                    const rect = tab.getBoundingClientRect();
                    tab.dispatchEvent(new MouseEvent("contextmenu", {
                      bubbles: true, cancelable: true, button: 2,
                      clientX: rect.left + rect.width / 2, clientY: rect.top,
                    }));
                  }}>{sheetName(id)}</Tab>
              </MenuTrigger>
              <MenuPopover><MenuList aria-label={sheetName(id)}>
                <MenuItem icon={<Edit16Regular/>} disabled={!enabled} onClick={() => startRename(id)}>{tr("重命名工作表", "Rename worksheet")}</MenuItem>
                <MenuItem icon={<Delete16Regular/>} disabled={!enabled || sheets.length < 2}
                  onClick={() => setSheetToDelete(id)}>{tr("删除工作表", "Delete worksheet")}</MenuItem>
              </MenuList></MenuPopover>
            </Menu>)}
          </TabList>
          {rename && <form key={rename.id} className="sheet-rename" onSubmit={renameSheet}>
            <Input size="small" autoFocus aria-label={tr("工作表名称", "Worksheet name")} value={rename.name}
              onFocus={event => event.currentTarget.select()}
              onChange={(_, data) => setRename({ ...rename, name: data.value })}
              onKeyDown={event => { if (event.key === "Escape") { event.preventDefault(); setRename(null); } }}/>
            <Button size="small" appearance="subtle" type="submit" icon={<Checkmark16Regular/>} disabled={!enabled || !rename.name.trim()}
              aria-label={tr("保存工作表名称", "Save worksheet name")}/>
            <Button size="small" appearance="subtle" icon={<Dismiss16Regular/>} onClick={() => setRename(null)}
              aria-label={tr("取消重命名", "Cancel rename")}/>
          </form>}
          <Tooltip content={tr("新建工作表", "New worksheet")} relationship="label" showDelay={HINT_DELAY}>
            <Button size="small" appearance="subtle" icon={<Add16Regular/>} disabled={!enabled} onClick={addSheet}/>
          </Tooltip>
        </div>
      </main>
      {panel && <aside id="inspector" className="inspector" aria-label={tr("单元格检查器", "Cell inspector")}
        style={{ width: Math.min(inspectorWidth, maxInspectorWidth) }}>
        <ResizeHandle label={tr("调整检查器宽度", "Resize inspector")} orientation="vertical" value={inspectorWidth} min={180} max={maxInspectorWidth} onResize={setInspectorWidth}/>
        <header className="inspector-heading"><strong>{tr("检查器", "Inspector")}</strong>
          <span className="inspector-coordinate">{coordinateText(selected)}</span>
          <Button size="small" appearance="subtle" icon={<Dismiss16Regular/>} aria-label={tr("关闭检查器", "Close inspector")} onClick={() => setPanel(false)}/>
        </header>
        <div className="pane">
          <dl className="details">
            <dt>{tr("坐标（列，行）", "Coordinates (column, row)")}</dt><dd>{coordinateText(selected)}</dd>
            <dt>{tr("类型", "Type")}</dt><dd>{current ? TYPE_LABEL[current.kind] : "—"}</dd>
            <dt>{isProgram ? tr("上次成功结果", "Last successful result") : tr("内容", "Contents")}</dt><dd id={isProgram ? "return-value" : undefined} className="cell-result">{inspectorValue}</dd>
            {(["background", "foreground"] as const).map(channel => {
              const color = current?.colors?.[channel];
              return <Fragment key={channel}>
                <dt>{channel === "background" ? tr("填充色", "Fill color") : tr("文字色", "Text color")}</dt>
                <dd>{color ? <span className="inspector-color"><span aria-hidden="true" style={{ backgroundColor: color }}/><code>{color}</code></span>
                  : current ? tr("默认", "Default") : "—"}</dd>
              </Fragment>;
            })}
            <dt>{tr("字体大小", "Font size")}</dt><dd>{current?.colors?.font_size ?? 13} px</dd>
            {isProgram && <>
              <dt>{tr("状态", "Status")}</dt><dd id="program-state" data-status={status}>{statusText}</dd>
              {current.run && <><dt>{tr("本次运行", "Current run")}</dt><dd>#{current.run.id} · {RUN_TRIGGER[current.run.trigger]}</dd></>}
              {apiOrigin && current.mode === "manual" && <><dt>{tr("外部接口", "External API")}</dt><dd>
                <Tooltip content={tr("向此地址发送 POST 请求可运行程序", "Send a POST request to this endpoint to run the program")} relationship="description" showDelay={HINT_DELAY}>
                  <Button size="small" appearance="subtle" onClick={copyEndpoint}>{tr("复制地址", "Copy endpoint")}</Button>
                </Tooltip>
              </dd></>}
              <dt>{tr("运行方式", "Run mode")}</dt><dd><Select size="small" aria-label={tr("运行方式", "Run mode")} value={current.mode ?? "manual"} disabled={!enabled || active}
                onChange={(_, data) => void perform([{ action: "set_mode", reactive: data.value === "reactive" }])}>
                <option value="manual">{tr("手动", "Manual")}</option><option value="reactive">{tr("自动", "Auto")}</option>
              </Select></dd>
              <dt><Tooltip content={tr("蓝色虚线标出程序的目标选择器选中的单元格", "The blue dashed outline marks the cells selected by the program")} relationship="description" showDelay={HINT_DELAY}>
                <span tabIndex={0} className="has-hint">{tr("目标选择器", "Target selector")}</span>
              </Tooltip></dt><dd><span id="selector-summary">{tr(`${current.selection_size} 格`, `${current.selection_size} ${current.selection_size === 1 ? "cell" : "cells"}`)}</span>
                {current.selection_cells?.cells.length ? <div className="inspector-hint">{displayCoordinates(current.selection_cells, "")}</div> : null}</dd>
              <dt>{tr("上次触发", "Last triggered by")}</dt><dd id="workflow-triggers">{displayCoordinates(current.triggers, current.last_run
                ? `#${current.last_run.id} · ${RUN_TRIGGER[current.last_run.trigger]}`
                : current.has_result ? tr("手动或初始化", "Manual run or initialization") : "—")}</dd>
              <dt>{tr("读取", "Reads from")}</dt><dd id="workflow-reads">{displayCoordinates(current.dependencies, tr("无", "None"))}</dd>
            </>}
            <dt>{tr("下游", "Dependents")}</dt><dd id="workflow-downstream">{displayCoordinates(current?.dependents ?? null, tr("无", "None"))}</dd>
          </dl>
          {isProgram && <details className="inspector-source" key={key}>
            <summary>{tr("已保存的源码", "Saved source")}</summary>
            {source ? <pre>{source}</pre> : <p className="inspector-hint">{tr("源码为空", "Source is empty")}</p>}
          </details>}
          {isProgram && current.program_error && <p className="workflow-error">{errorText(current.program_error)}</p>}
        </div>
      </aside>}
    </div>
    </div>
    {programEditor && <main className="program-editor" aria-label={tr("程序编辑器", "Program editor")}>
      <div className="program-editor-bar">
        <Button size="small" appearance="subtle" icon={<ArrowLeft16Regular/>} onClick={closeProgramEditor}>{tr("返回工作表", "Back to worksheet")}</Button>
        <span className="divider"/>
        <strong>{tr(`程序 ${coordinateText(selected)}`, `Program ${coordinateText(selected)}`)}</strong>
        <div className="editor-actions">
          <span id="edit-state">{changed ? tr("未保存", "Unsaved") : ""}</span>
          <Tooltip content={tr("Ctrl 或 ⌘ + S", "Ctrl or ⌘ + S")} relationship="description" showDelay={HINT_DELAY}>
            <Button size="small" appearance="subtle" disabled={!enabled || !isProgram || !changed || active} onClick={saveCode}>{tr("保存", "Save")}</Button>
          </Tooltip>
          <Tooltip content={tr("Ctrl 或 ⌘ + Enter", "Ctrl or ⌘ + Enter")} relationship="description" showDelay={HINT_DELAY}>
            <Button size="small" appearance="primary" icon={<Play16Filled/>} disabled={!enabled || !isProgram || active} onClick={runCode}>{tr("运行", "Run")}</Button>
          </Tooltip>
          <Tooltip content={logLabel} relationship="label" showDelay={HINT_DELAY}>
            <Button size="small" appearance="subtle" icon={<DocumentBulletList16Regular/>} aria-expanded={logOpen}
              aria-controls="execution-log" onClick={() => setLogOpen(value => !value)}/>
          </Tooltip>
        </div>
      </div>
      {isProgram && <VirelEditor key={key} code={code} readOnly={busy} error={sourceErrors[key]}
        save={saveCode} run={runCode} change={value => {
          setDrafts(previous => ({ ...previous, [key]: value }));
          setSourceErrors(previous => previous[key] ? { ...previous, [key]: undefined } : previous);
        }}/>}
    </main>}
    <section id="execution-log" aria-label={tr("执行日志", "Execution log")} className="log-panel" hidden={!logOpen}
      style={{ flexBasis: Math.min(logHeight, maxLogHeight) }}>
      <ResizeHandle label={tr("调整日志高度", "Resize execution log")} orientation="horizontal" value={logHeight} min={90} max={maxLogHeight} onResize={setLogHeight}/>
      <header><strong>{tr("执行日志", "Execution log")}</strong><Button size="small" appearance="subtle" icon={<Dismiss16Regular/>}
        aria-label={tr("关闭执行日志", "Close execution log")} onClick={() => setLogOpen(false)}/></header>
      {logs.length ? <ol id="logs">{logs.map((item, index) => <li key={index} className={item.error ? "error" : ""}>{item.text}</li>)}</ol> : <p className="empty-pane">{tr("暂无执行记录", "No runs yet")}</p>}
    </section>
    <footer className="status-bar">
      <span id="feedback" role="status" className={visibleFeedback.error ? "error" : ""} title={visibleFeedback.text}>{visibleFeedback.text}</span>
      {programEditor ? <><span>Virel</span><span>{current?.value ? tr(`结果 ${current.value}`, `Result ${current.value}`) : statusText}</span></> : <>
        <span id="position" hidden={panel}>{coordinateText(selected)}</span>
        <Tooltip content={tr("拖动框选，Shift 扩展选区，Ctrl 或 ⌘ 多选，F2 编辑", "Drag to select a range, Shift to extend, Ctrl or ⌘ to add, F2 to edit")} relationship="description" showDelay={HINT_DELAY}>
          <Button size="small" className="grid-help" appearance="subtle" icon={<QuestionCircle16Regular/>} aria-label={tr("网格快捷键", "Grid shortcuts")}/>
        </Tooltip>
        <Slider size="small" min={75} max={150} step={5} value={zoom} aria-label={tr("缩放网格", "Grid zoom")} onChange={(_, data) => setZoom(data.value)}/><span className="zoom-value">{zoom}%</span>
      </>}
    </footer>
    <input ref={fileInput} hidden type="file" accept=".json,.lattice.json,application/json" onChange={async event => {
      const file = event.currentTarget.files?.[0];
      event.currentTarget.value = "";
      if (!file) return;
      if (file.size > 12 * 1024 * 1024) { report(tr("文件超过 12 MiB", "File exceeds 12 MiB"),true); return; }
      try { await perform([{ action: "import_workbook", contents: await file.text() }]); }
      catch (error) { report(String(error),true,true); }
    }}/>
    <Dialog open={sheetToDelete !== null} onOpenChange={(_, data) => { if (!data.open) setSheetToDelete(null); }}>
      <DialogSurface><DialogBody>
        <DialogTitle>{sheetToDelete !== null && tr(`删除「${sheetName(sheetToDelete)}」？`, `Delete “${sheetName(sheetToDelete)}”?`)}</DialogTitle>
        <DialogContent>{tr("该工作表里的数据和程序将被删除。", "This worksheet's data and programs will be deleted.")}</DialogContent>
        <DialogActions><Button onClick={() => setSheetToDelete(null)}>{tr("取消", "Cancel")}</Button>
          <Button appearance="primary" disabled={!enabled} onClick={removeSheet}>{tr("删除", "Delete")}</Button></DialogActions>
      </DialogBody></DialogSurface>
    </Dialog>
    {exportOpen && <PdfExport sheetId={sheetId} view={view} selected={selected} areas={areas} onClose={() => setExportOpen(false)}/>}
    <Dialog open={search} onOpenChange={(_, data) => setSearch(data.open)}>
      <DialogSurface className="command-dialog" aria-label={tr("全局功能搜索", "Command search")}>
        <DialogBody><DialogContent>
          <Input autoFocus className="search-line" aria-label={tr("搜索功能关键词", "Search commands")} contentBefore={<Search20Regular/>} placeholder={tr("输入功能名称或关键词…", "Enter a command or keyword…")} value={query} onChange={(_, data) => setQuery(data.value)} onKeyDown={event => {
            if (event.key !== "Enter") return;
            const match = commands.find(command => !command.disabled);
            if (match) { setSearch(false); requestAnimationFrame(match.run); }
          }}/>
          <div id="search-results">
            {commands.length ? commands.map(command => <Button key={command.title} appearance="subtle" className="command" disabled={command.disabled}
              onClick={() => { setSearch(false); requestAnimationFrame(command.run); }}>{command.title}<small>{command.category}</small></Button>) : <div className="no-commands">{tr("没有匹配的功能", "No matching commands")}</div>}
          </div>
        </DialogContent></DialogBody>
      </DialogSurface>
    </Dialog>
    </div>
  </FluentProvider></LocaleContext.Provider>;
}

createRoot(document.getElementById("root")!).render(<App/>);
