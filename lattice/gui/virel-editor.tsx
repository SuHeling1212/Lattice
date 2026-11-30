import { useContext, useLayoutEffect, useRef } from "react";
import { Compartment, EditorState, Prec } from "@codemirror/state";
import { Decoration, EditorView, keymap, lineNumbers, highlightActiveLine, placeholder } from "@codemirror/view";
import { defaultKeymap, history, historyKeymap } from "@codemirror/commands";
import { acceptCompletion, autocompletion, closeBrackets, closeBracketsKeymap, pickedCompletion, startCompletion, type Completion, type CompletionContext } from "@codemirror/autocomplete";
import { HighlightStyle, StreamLanguage, syntaxHighlighting, syntaxTree } from "@codemirror/language";
import { setDiagnostics } from "@codemirror/lint";
import { tags as t } from "@lezer/highlight";
import type { CoreError } from "./engine";
import { errorLabel, LocaleContext, translate, type Translate } from "./locale";

const keywords = new Set("if else while break continue return func class extends new init this super try catch link public private and or not".split(" "));
const bindings = ["__self__", "__selector__", "__selection__", "__current__"];
const api = {
  grid: ["cell(x, y)", "cell(x, y, sheetId)", "range(x1, y1, x2, y2)", "range(x1, y1, x2, y2, sheetId)", "sheetId()", "select(target, ...)", "selection()", "selector()", "current()", "self()"],
  workflow: ["input()", "wait(x, y) / wait(cell)", "httpGet(url)", "httpPost(url, body)", "json(text, path)"],
  math: ["sum(values)", "average(values)", "sort(values)", "product(values)", "pow(base, exponent)", "abs(value)", "min(a, b)", "max(a, b)", "factorial(n)"],
  cell: ["get()", "sheetId()", "set(value)", "clear()", "x()", "y()", "type()", "empty()", "offset(dx, dy)", "fillColor()", "textColor()", "fontSize()", "source()", "status()", "mode()", "setFillColor(color)", "setTextColor(color)", "setFontSize(size)", "setType(type)", "setSource(source)", "setMode(mode)"],
  selection: ["size()", "empty()", "objects()", "cells()", "values()", "contains(cell)", "union(other)", "intersection(other)", "difference(other)", "offset(dx, dy)", "bounds()", "fill(value)", "clear()", "width()", "height()", "matrix()", "setMatrix(rows)"],
  selector: ["selection()", "current()", "select(target, ...)", "add(target, ...)", "remove(target, ...)", "move(dx, dy)", "clear()"],
} as const;

const language = StreamLanguage.define({
  name: "virel",
  languageData: { commentTokens: { line: "//" }, closeBrackets: { brackets: ["(", "[", "{", '"'] } },
  startState: () => ({ string: false }),
  token(stream, state) {
    if (!state.string) {
      if (stream.eatSpace()) return null;
      if (stream.match("//")) { stream.skipToEnd(); return "comment"; }
      if (stream.match(/^[0-9]+(?:\.[0-9]+)?/)) return "number";
      if (stream.match(/^[A-Za-z_][A-Za-z0-9_]*/)) {
        const word = stream.current();
        if (word === "null" || word === "true" || word === "false") return "atom";
        if (keywords.has(word)) return "keyword";
        if (word === "grid" || word === "math" || word === "workflow" || bindings.includes(word)) return "variableName.special";
        return /^\s*\(/.test(stream.string.slice(stream.pos)) ? "variableName.function" : "variableName";
      }
      if (!stream.eat('"')) {
        const character = stream.next();
        if (character === "(" || character === ")") return "paren";
        if (character === "[" || character === "]") return "squareBracket";
        if (character === "{" || character === "}") return "brace";
        return null;
      }
      state.string = true;
    }
    while (!stream.eol()) {
      const character = stream.next();
      if (character === "\\") stream.next();
      else if (character === '"') { state.string = false; break; }
    }
    return "string";
  },
});

const highlighting = HighlightStyle.define([
  { tag: [t.keyword, t.atom], color: "var(--code-keyword)" },
  { tag: t.string, color: "var(--code-string)" },
  { tag: t.number, color: "var(--code-number)" },
  { tag: t.paren, color: "var(--code-paren)" },
  { tag: t.squareBracket, color: "var(--code-square)" },
  { tag: t.brace, color: "var(--code-brace)" },
  { tag: t.comment, color: "var(--muted)", fontStyle: "italic" },
  { tag: [t.function(t.variableName), t.special(t.variableName)], color: "var(--blue-strong)" },
]);

const opening = "([{";
const closing = ")]}";

function delimiterPartner(code: string, from: number, direction: 1 | -1, limit = code.length): number {
  const starts = direction === 1 ? opening : closing;
  const ends = direction === 1 ? closing : opening;
  const expected: string[] = [];
  for (let at = from; at >= 0 && at < code.length && Math.abs(at - from) <= limit; at += direction) {
    const character = code[at];
    const start = starts.indexOf(character);
    if (start >= 0) expected.push(ends[start]);
    else if (ends.includes(character)) {
      if (expected.pop() !== character) return -1;
      if (expected.length === 0) return at;
    }
  }
  return -1;
}

function codeOnly(source: string): string {
  // Preserve editor offsets and line breaks while ignoring quotes and brackets in text.
  return source.replace(/"(?:\\[\s\S]|[^"\\])*"?|\/\/[^\n]*/g, text => text.replace(/[^\n]/g, " "));
}

const matching = Decoration.mark({ class: "cm-matchingBracket" });
const unmatched = Decoration.mark({ class: "cm-nonmatchingBracket" });
const coloredMatches = EditorView.decorations.compute(["doc", "selection"], state => {
  const positions = state.selection.ranges.flatMap(range => range.empty ? [range.head] : []);
  const brackets = opening + closing;
  const isBracket = (at: number) => at >= 0 && at < state.doc.length && brackets.includes(state.sliceDoc(at, at + 1));
  if (!positions.some(head => isBracket(head - 1) || isBracket(head))) return Decoration.none;

  const code = codeOnly(state.doc.toString());
  const marks = new Map<number, Decoration>();
  for (const head of positions) {
    const from = [head - 1, head].find(at => at >= 0 && at < code.length && brackets.includes(code[at]));
    if (from === undefined) continue;
    const partner = delimiterPartner(code, from, opening.includes(code[from]) ? 1 : -1, 10_000);
    marks.set(from, partner < 0 ? unmatched : matching);
    if (partner >= 0) marks.set(partner, matching);
  }
  return Decoration.set([...marks].map(([at, mark]) => mark.range(at, at + 1)), true);
});

type Receiver = keyof typeof api;
type ValueKind = Receiver | "cellArray";

function descriptions(tr: Translate): Partial<Record<Receiver, Record<string, string>>> {
  return {
    grid: {
      select: tr("替换当前程序的选区并返回选区对象。示例：grid.select({[1, 1], [2, 2]}, [1, 3])", "Replaces the program's selection and returns it. Example: grid.select({[1, 1], [2, 2]}, [1, 3])"),
      range: tr("使用两个对角坐标创建矩形，两个对角都包含在选区内。", "Returns a rectangle that includes both corner cells."),
      cell: tr("按 [列, 行] 对应的两个参数取得单元格。坐标从 1 开始。", "Returns a cell by column and row. Both coordinates start at 1."),
    },
    selector: {
      select: tr("替换当前程序的选区。参数可以是 [列, 行]、矩形或其他选区。", "Replaces the program's selection. Accepts [column, row], rectangles, or other selections."),
      add: tr("把传入的坐标、矩形或选区加入当前选区。", "Adds coordinates, rectangles, or selections to the current selection."),
      remove: tr("从当前选区移除传入的坐标、矩形或选区。", "Removes coordinates, rectangles, or selections from the current selection."),
    },
    selection: {
      objects: tr("返回目标对象数组，保留单格和矩形。", "Returns the target objects as an array, preserving individual cells and rectangles."),
      cells: tr("把选区展开为单元格句柄数组。", "Expands the selection into an array of cell handles."),
      values: tr("返回选区内各单元格的值组成的数组，例如 math.sum(readings.values())。", "Returns an array of cell values. Example: math.sum(readings.values())."),
    },
    cell: {
      setFillColor: tr("在手动程序中设置填充色。使用 #RRGGBB，传 null 恢复默认。", "Set the fill color from a manual program. Use #RRGGBB or pass null to reset."),
      setTextColor: tr("在手动程序中设置文字色。使用 #RRGGBB，传 null 恢复默认。", "Set the text color from a manual program. Use #RRGGBB or pass null to reset."),
      setType: tr("转换单元格类型，例如 number、string、bool、empty 或 program。", "Convert the cell type to number, string, bool, empty, or program."),
      setSource: tr("保存另一个程序单元格的源码。", "Save the source of another program cell."),
      mode: tr("读取程序的执行模式，返回 manual 或 reactive。普通格返回 null。", "Read the program mode: manual or reactive; null for regular cells."),
      setMode: tr("设置另一个程序的执行模式。传 manual 或 reactive。", "Set another program's execution mode to manual or reactive."),

      fillColor: tr("返回自定义填充色（#RRGGBB）。使用默认颜色时返回 null。", "Returns the custom fill color (#RRGGBB), or null when the default is used."),
      textColor: tr("返回自定义文字颜色（#RRGGBB）。使用默认颜色时返回 null。", "Returns the custom text color (#RRGGBB), or null when the default is used."),
      fontSize: tr("返回自定义字号（8–72），默认时返回 null。", "Returns the custom font size (8–72), or null when default."),
      setFontSize: tr("设置字号 8–72；传 null 恢复默认 13。", "Set font size 8–72; pass null for default 13."),
      source: tr("读取单元格中已保存的程序源码。普通单元格返回 null。", "Reads the saved source of a program cell. Regular cells return null."),
      status: tr("读取程序的执行状态，例如 running 或 failed。普通单元格返回 null。", "Reads the program status, such as running or failed. Regular cells return null."),
      get: tr("读取单元格的值。空单元格返回 null。", "Reads the cell value. Empty cells return null."),
      set: tr("写入单元格。程序单元格受保护。", "Writes a cell value. Program cells are protected."),
      clear: tr("清空普通单元格。", "Clears a regular cell."),
      x: tr("返回列号，从 1 开始。", "Returns the column number, starting at 1."),
      y: tr("返回行号，从 1 开始。", "Returns the row number, starting at 1."),
      type: tr("返回单元格类型，例如 number、string 或 program。", "Returns the cell type, such as number, string, or program."),
      empty: tr("判断单元格的类型是否为空。", "Reports whether the cell type is empty."),
      offset: tr("返回相对坐标处的单元格。两个偏移量都须为整数。", "Returns the cell at the given relative offset. Both offsets must be integers."),
    },
    math: {
      sum: tr("把数值数组里的数相加。示例：math.sum(readings.values())", "Adds the numbers in an array. Example: math.sum(readings.values())."),
      average: tr("计算数值数组的算术平均值。示例：math.average(readings.values())", "Computes the arithmetic mean of the numbers in an array. Example: math.average(readings.values())."),
      sort: tr("返回升序排列的新数组；数组须全部是数值或全部是文本。", "Returns a new array in ascending order; all entries must be numbers or all text."),
    },
  };
}

function functionChoice(signature: string, help?: string): Completion {
  const name = signature.slice(0, signature.indexOf("("));
  const detail = signature.slice(name.length);
  return {
    label: name,
    detail,
    type: "function",
    info: help ? () => {
      const element = document.createElement("div");
      element.className = "virel-completion-help";
      element.textContent = help;
      return element;
    } : undefined,
    apply(view, completion, from, to) {
      const following = view.state.sliceDoc(to);
      const existingOpen = /^\s*\(/.exec(following);
      const insert = existingOpen ? name : name + "()";
      const cursor = from + insert.length + (existingOpen ? existingOpen[0].length : detail === "()" ? 0 : -1);
      view.dispatch({
        changes: { from, to, insert },
        selection: { anchor: cursor },
        annotations: pickedCompletion.of(completion),
        userEvent: "input.complete",
      });
    },
  };
}

const builtins = new Map<string, ValueKind>([
  ["grid", "grid"], ["math", "math"], ["workflow", "workflow"],
  ["__self__", "cell"], ["__current__", "cell"],
  ["__selection__", "selection"], ["__selector__", "selector"],
]);

const returnKinds: Partial<Record<ValueKind, Record<string, ValueKind>>> = {
  grid: { cell: "cell", current: "cell", self: "cell", range: "selection", select: "selection", selection: "selection", selector: "selector" },
  selector: { current: "cell", selection: "selection" },
  cell: { offset: "cell" },
  selection: { union: "selection", intersection: "selection", difference: "selection", offset: "selection", bounds: "selection", cells: "cellArray" },
};

function receiverBefore(code: string, end: number, variables: ReadonlyMap<string, ValueKind>, depth = 0): ValueKind | undefined {
  if (depth >= 24) return undefined;
  while (end > 0 && /\s/.test(code[end - 1])) end--;
  if (code[end - 1] === "]") {
    const index = delimiterPartner(code, end - 1, -1);
    if (index >= 0 && receiverBefore(code, index, variables, depth + 1) === "cellArray") return "cell";
    return undefined;
  }
  const call = code[end - 1] === ")";
  const nameEnd = call ? delimiterPartner(code, end - 1, -1) : end;
  if (nameEnd < 0) return undefined;
  const name = /\b([A-Za-z_]\w*)\s*$/.exec(code.slice(0, nameEnd));
  if (!name) return undefined;
  const prefix = code.slice(0, name.index).trimEnd();
  if (!prefix.endsWith(".")) return call ? undefined : variables.get(name[1]);
  if (!call) return undefined;
  const receiver = receiverBefore(code, prefix.length - 1, variables, depth + 1);
  return receiver && returnKinds[receiver]?.[name[1]];
}

function assignedKinds(code: string): Map<string, ValueKind> {
  const variables = new Map(builtins);
  for (const assignment of code.matchAll(/(?:^|[\n;]|\{)[ \t]*([A-Za-z_]\w*)[ \t]*=(?!=)[ \t]*/g)) {
    const from = assignment.index + assignment[0].length;
    let end = from;
    for (; end < code.length; end++) {
      const character = code[end];
      if (character === ";" || character === "\n") break;
      if (opening.includes(character)) {
        const partner = delimiterPartner(code, end, 1);
        if (partner < 0) break;
        end = partner;
      }
    }
    if (end === code.length) break;
    const name = assignment[1];
    const kind = receiverBefore(code.slice(from, end), end - from, variables);
    if (kind) variables.set(name, kind);
    else variables.delete(name);
  }
  return variables;
}

function complete(context: CompletionContext, tr: Translate) {
  const word = context.matchBefore(/\w*/);
  if (!word || /^\d/.test(word.text)) return null;
  const source = context.state.doc.toString();
  const code = codeOnly(source);
  const previous = context.pos - 1;
  if (previous >= 0 && code[previous] === " " && source[previous] !== " ") return null;
  // Also suppress completion after spaces inside a comment or a string.
  const token = syntaxTree(context.state).resolveInner(context.pos, -1);
  if ((token.name === "comment" || token.name === "string") && (
    context.pos < token.to || token.name === "comment" || !source.slice(token.from, token.to).endsWith('"')
  )) return null;

  const to = context.pos + (/^\w*/.exec(code.slice(context.pos))?.[0].length ?? 0);
  const before = code.slice(0, word.from).trimEnd();
  if (before.endsWith(".")) {
    const kind = receiverBefore(before, before.length - 1, assignedKinds(before));
    if (!kind || kind === "cellArray") return null;
    const help = descriptions(tr)[kind];
    return { from: word.from, to, options: api[kind].map(signature => functionChoice(signature, help?.[signature.split("(")[0]])) };
  }
  if (!context.explicit && word.from === word.to) return null;

  const options = new Map<string, Completion>();
  for (const label of [...keywords, "true", "false", "null"]) options.set(label, { label, type: "keyword" });
  for (const label of [...builtins.keys()]) options.set(label, { label, type: "variable" });
  for (const match of code.matchAll(/\bfunc\s+([A-Za-z_]\w*)\s*\(([^\r\n)]*)\)/g)) {
    options.set(match[1], functionChoice(`${match[1]}(${match[2].trim()})`));
  }
  for (const match of code.slice(0, word.from).matchAll(/\bclass\s+([A-Za-z_]\w*)|(?:^|[\n;]|\{)[ \t]*([A-Za-z_]\w*)[ \t]*=(?!=)/g)) {
    const label = match[1] ?? match[2];
    if (!options.has(label)) options.set(label, { label, type: match[1] ? "class" : "variable" });
  }
  return { from: word.from, to, options: [...options.values()] };
}

type Props = {
  code: string;
  readOnly: boolean;
  error?: CoreError;
  change: (code: string) => void;
  save: () => void;
  run: () => void;
};

function localizedEditor(tr: Translate) {
  return [
    placeholder(tr("输入 Virel 代码", "Enter Virel code")),
    EditorView.contentAttributes.of({ "aria-label": tr("Virel 源代码", "Virel source code") }),
    EditorState.phrases.of({
      Completions: tr("补全候选", "Completions"),
      Diagnostics: tr("代码诊断", "Diagnostics"),
      "No diagnostics": tr("没有诊断信息", "No diagnostics"),
      "Control character": tr("控制字符", "Control character"),
      close: tr("关闭", "Close"),
    }),
  ];
}

export function VirelEditor(props: Props) {
  const tr = translate[useContext(LocaleContext)];
  const currentTranslation = useRef(tr);
  currentTranslation.current = tr;
  const localeMode = useRef(new Compartment());
  const host = useRef<HTMLDivElement>(null);
  const view = useRef<EditorView | null>(null);
  const mode = useRef(new Compartment());
  const latest = useRef(props);
  latest.current = props;

  useLayoutEffect(() => {
    const editor = new EditorView({
      parent: host.current!,
      doc: latest.current.code,
      extensions: [
        lineNumbers(), highlightActiveLine(), localeMode.current.of(localizedEditor(currentTranslation.current)), history(), language, syntaxHighlighting(highlighting),
        coloredMatches, closeBrackets(), autocompletion({ override: [context => complete(context, currentTranslation.current)], activateOnTypingDelay: 60, interactionDelay: 0 }),
        EditorView.contentAttributes.of({ spellcheck: "false", autocapitalize: "off" }),
        mode.current.of(EditorState.readOnly.of(latest.current.readOnly)),
        Prec.highest(keymap.of([
          { key: "Tab", run: acceptCompletion },
          { key: "Ctrl-Space", run: startCompletion },
          { key: "Mod-s", run: () => { latest.current.save(); return true; } },
          { key: "Mod-Enter", run: () => { latest.current.run(); return true; } },
        ])),
        keymap.of([...closeBracketsKeymap, ...defaultKeymap, ...historyKeymap]),
        EditorView.updateListener.of(update => {
          if (update.docChanged) latest.current.change(update.state.doc.toString());
        }),
      ],
    });
    view.current = editor;
    editor.focus();
    return () => { view.current = null; editor.destroy(); };
  }, []);

  useLayoutEffect(() => {
    view.current?.dispatch({ effects: localeMode.current.reconfigure(localizedEditor(tr)) });
  }, [tr]);

  useLayoutEffect(() => {
    view.current?.dispatch({ effects: mode.current.reconfigure(EditorState.readOnly.of(props.readOnly)) });
  }, [props.readOnly]);

  useLayoutEffect(() => {
    const editor = view.current;
    if (!editor) return;
    const diagnostics = [];
    const [row, column] = props.error?.location ?? [];
    if (props.error && row && column && row <= editor.state.doc.lines) {
      const line = editor.state.doc.line(row);
      const characters = [...line.text];
      const from = line.from + characters.slice(0, column - 1).join("").length;
      const to = from + (characters[column - 1]?.length ?? 0);
      diagnostics.push({ from, to, severity: "error" as const, message: errorLabel(props.error.kind, props.error.message, tr) });
    }
    editor.dispatch(setDiagnostics(editor.state, diagnostics));
  }, [props.error, tr]);

  return <div id="code" className="virel-editor" ref={host}/>;
}
