import { useTranslate } from "./locale";
import {
  useCallback, useEffect, useLayoutEffect, useRef, useState,
  type CSSProperties, type KeyboardEvent,
} from "react";
import { DEFAULT_HEIGHT, DEFAULT_WIDTH, HeaderResize } from "./header-resize";
import type { Cell, Point, View } from "./engine";

export const MAX_COORDINATE = 0xffffffff;
const HEADER_WIDTH = 46;
const HEADER_HEIGHT = 29;
export type Area = [Point, Point];
export const same = (a: Point, b: Point) => a[0] === b[0] && a[1] === b[1];
export const cellKey = ([x, y]: Point) => `${x},${y}`;
export function bounds([a, b]: Area): [number, number, number, number] {
  return [Math.min(a[0], b[0]), Math.min(a[1], b[1]), Math.max(a[0], b[0]), Math.max(a[1], b[1])];
}
function includes(area: Area, x: number, y: number) {
  const [left, top, right, bottom] = bounds(area);
  return x >= left && x <= right && y >= top && y <= bottom;
}

type Props = {
  view: View;
  selected: Point;
  areas: Area[];
  cells: Cell[];
  dark: boolean;
  zoom: number;
  disabled: boolean;
  picking: boolean;
  rowHeights?: Record<number, number>;
  rowFontSizes?: Record<number, number>;
  onRowHeight: (row: number, height?: number) => void;
  columnWidths?: Record<number, number>;
  onColumnWidth: (column: number, width: number) => void;
  onHeader: (axis: "row" | "column", index: number, multiple: boolean) => void;
  onConfirmRange: () => void;
  onDelete: () => void;
  onPaste: (text: string) => void;
  onViewport: (columns: number, rows: number) => void;
  onScroll: (columnDelta: number, rowDelta: number) => void;
  onSelect: (point: Point, extend: boolean, multiple: boolean, reveal?: boolean) => void;
  onRange: (area: Area, multiple: boolean) => void;
  onEdit: (point: Point) => void;
  onEnter: (text: string) => void;
  onCancel: () => void;
  edit: { point: Point; text: string } | null;
};

function axisLayout(origin: number, sizeAt: (index: number) => number, zoom: number, limit: number, viewport: number) {
  const lengths = Array.from({ length: limit }, (_, index) => Math.round(sizeAt(origin + index) * zoom / 100));
  const stops = [0];
  for (const length of lengths) stops.push(stops[stops.length - 1] + length);
  const end = lengths.findIndex((_, index) => stops[index] >= viewport);
  return { lengths, stops, count: end < 0 ? limit : Math.min(limit, end + 1) };
}

export function Grid(props: Props) {
  const tr = useTranslate();
  const host = useRef<HTMLDivElement>(null);
  const canvas = useRef<HTMLCanvasElement>(null);
  const dragStart = useRef<Point | null>(null);
  const dragged = useRef(false);
  const touchStart = useRef<{ x: number; y: number } | null>(null);
  const frame = useRef(0);
  const movement = useRef<Point>([0, 0]);
  const [dragArea, setDragArea] = useState<{ area: Area; multiple: boolean }>();
  const [size, setSize] = useState({ width: 0, height: 0 });
  const { onViewport, onScroll } = props;
  const lastTap = useRef<{ point: Point; time: number } | null>(null);
  const [firstColumn, firstRow] = props.view.origin;
  const rowHeight = (row: number) => props.rowHeights?.[row] ??
    Math.max(DEFAULT_HEIGHT, Math.ceil((props.rowFontSizes?.[row] ?? 13) * 1.35) + 8);
  const { lengths: widths, stops: starts, count: columnCount } =
    axisLayout(firstColumn, column => props.columnWidths?.[column] ?? DEFAULT_WIDTH, props.zoom, 24, size.width - HEADER_WIDTH);
  const { lengths: heights, stops: rowStarts, count: rowCount } =
    axisLayout(firstRow, rowHeight, props.zoom, 64, size.height - HEADER_HEIGHT);
  const cellWidth = widths[0];
  const cellHeight = heights[0];
  const [fractionX, fractionY] = props.view.offset ?? [0, 0];
  const offsetX = fractionX * cellWidth;
  const offsetY = fractionY * cellHeight;

  useLayoutEffect(() => {
    const node = host.current!;
    const observer = new ResizeObserver(([entry]) => {
      setSize({ width: Math.floor(entry.contentRect.width), height: Math.floor(entry.contentRect.height) });
    });
    observer.observe(node);
    return () => observer.disconnect();
  }, []);
  useEffect(() => {
    if (!size.width || !size.height) return;
    onViewport(columnCount, rowCount);
  }, [size, columnCount, rowCount, onViewport]);

  const move = useCallback((dx: number, dy: number) => {
    movement.current[0] += dx / cellWidth;
    movement.current[1] += dy / cellHeight;
    if (frame.current) return;
    frame.current = requestAnimationFrame(() => {
      frame.current = 0;
      const [columns, rows] = movement.current;
      movement.current = [0, 0];
      onScroll(columns, rows);
    });
  }, [cellWidth, cellHeight, onScroll]);

  useEffect(() => {
    const node = host.current!;
    function scroll(event: WheelEvent) {
      if (event.ctrlKey) return;
      event.preventDefault();
      const scale = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? size.height : 1;
      const horizontal = event.shiftKey && !event.deltaX;
      move((horizontal ? event.deltaY : event.deltaX) * scale, (horizontal ? 0 : event.deltaY) * scale);
    }
    node.addEventListener("wheel", scroll, { passive: false });
    return () => {
      node.removeEventListener("wheel", scroll);
      cancelAnimationFrame(frame.current);
      frame.current = 0;
      movement.current = [0, 0];
    };
  }, [move, size.height]);

  useLayoutEffect(() => {
    if (!size.width || !size.height) return;
    const node = canvas.current!;
    const ratio = devicePixelRatio || 1;
    const pixelWidth = Math.round(size.width * ratio), pixelHeight = Math.round(size.height * ratio);
    if (node.width !== pixelWidth) node.width = pixelWidth;
    if (node.height !== pixelHeight) node.height = pixelHeight;
    const context = node.getContext("2d")!;
    context.setTransform(ratio, 0, 0, ratio, 0, 0);
    draw(context, node, size, dragArea ? {
      ...props,
      areas: dragArea.multiple ? [...props.areas, dragArea.area] : [dragArea.area],
    } : props, widths, starts, heights, rowStarts, offsetX, offsetY);
  }, [size, props, cellWidth, cellHeight, offsetX, offsetY, dragArea]);

  function pointFromEvent(event: { clientX: number; clientY: number }): Point | null {
    const rect = canvas.current!.getBoundingClientRect();
    const xInGrid = event.clientX - rect.left - HEADER_WIDTH;
    const yInGrid = event.clientY - rect.top - HEADER_HEIGHT;
    if (xInGrid < 0 || yInGrid < 0 || event.clientX >= rect.right || event.clientY >= rect.bottom) return null;
    const [x, y] = props.view.origin;
    const column = widths.findIndex((_, index) => xInGrid + offsetX < starts[index + 1]);
    const row = heights.findIndex((_, index) => yInGrid + offsetY < rowStarts[index + 1]);
    return column >= 0 && column < props.view.width && row >= 0 && row < props.view.height ? [x + column, y + row] : null;
  }

  function keyDown(event: KeyboardEvent) {
    if (event.target !== canvas.current || props.disabled) return;
    const arrows: Record<string, Point> = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] };
    const direction = arrows[event.key];
    if (direction) {
      event.preventDefault();
      const point = props.selected.map((axis, index) => Math.min(MAX_COORDINATE, Math.max(1, axis + direction[index]))) as Point;
      props.onSelect(point, event.shiftKey, event.ctrlKey || event.metaKey);
    } else if (event.key === "Enter" || event.key === "F2") {
      event.preventDefault();
      if (props.picking && event.key === "Enter") props.onConfirmRange();
      else props.onEdit(props.selected);
    } else if (event.key === "Delete") {
      event.preventDefault();
      props.onDelete();
    } else if (event.key === "Escape") {
      props.onCancel();
    }
  }

  const edit = props.edit;
  const editColors = edit && props.cells.find(cell => cell.x === edit.point[0] && cell.y === edit.point[1])?.colors;
  const editColumn = edit ? edit.point[0] - firstColumn : -1;
  const editRow = edit ? edit.point[1] - firstRow : -1;
  const style: CSSProperties | undefined = edit ? {
    left: HEADER_WIDTH + starts[editColumn] - offsetX,
    top: HEADER_HEIGHT + rowStarts[editRow] - offsetY,
    width: widths[editColumn],
    height: heights[editRow],
    backgroundColor: editColors?.background ?? undefined,
    color: editColors?.foreground ?? undefined,
    fontSize: `${(editColors?.font_size ?? 13) * props.zoom / 100}px`,
  } : undefined;
  return <div className={`viewport${props.picking ? " picking" : ""}`} ref={host} onKeyDown={keyDown}>
    <canvas ref={canvas} id="grid" tabIndex={0} aria-label={tr("二维工作表，使用方向键移动，按 Enter 编辑", "Worksheet grid. Use arrow keys to move and Enter to edit.")}
      onPaste={event => {
        if (props.disabled || props.picking) return;
        const text = event.clipboardData.getData("text/plain");
        if (text) { event.preventDefault(); props.onPaste(text); }
      }}
      onPointerDown={event => {
        dragged.current = false;
        if (props.disabled || event.button !== 0 || event.shiftKey) return;
        if (event.pointerType === "touch") {
          event.currentTarget.setPointerCapture(event.pointerId);
          if (!props.picking) {
            touchStart.current = { x: event.clientX, y: event.clientY };
            return;
          }
        }
        dragStart.current = pointFromEvent(event);
      }}
      onPointerMove={event => {
        if (touchStart.current && event.pointerType === "touch") {
          const dx = touchStart.current.x - event.clientX, dy = touchStart.current.y - event.clientY;
          if (dragged.current || Math.hypot(dx, dy) > 5) {
            dragged.current = true;
            touchStart.current = { x: event.clientX, y: event.clientY };
            move(dx, dy);
          }
          return;
        }
        if (!dragStart.current || !(event.buttons & 1)) return;
        const point = pointFromEvent(event);
        setDragArea(point && !same(dragStart.current, point)
          ? { area: [dragStart.current, point], multiple: event.ctrlKey || event.metaKey }
          : undefined);
      }}
      onPointerUp={event => {
        const tapping = touchStart.current && !dragged.current && !props.disabled;
        touchStart.current = null;
        const start = dragStart.current;
        dragStart.current = null;
        setDragArea(undefined);
        const end = pointFromEvent(event);
        if (tapping && end) {
          dragged.current = true;
          const previous = lastTap.current;
          if (previous && same(previous.point, end) && event.timeStamp - previous.time < 350) {
            lastTap.current = null;
            props.onEdit(end);
          } else {
            lastTap.current = { point: end, time: event.timeStamp };
            props.onSelect(end, false, false, false);
          }
        } else if (start && end && !same(start, end) && !props.disabled) {
          lastTap.current = null;
          dragged.current = true;
          props.onRange([start, end], event.ctrlKey || event.metaKey);
        }
      }}
      onPointerLeave={() => { dragStart.current = null; setDragArea(undefined); }}
      onPointerCancel={() => { touchStart.current = null; dragStart.current = null; setDragArea(undefined); }}
      onClick={event => {
        if (dragged.current) return;
        const point = pointFromEvent(event);
        if (point && !props.disabled) props.onSelect(point, event.shiftKey, event.ctrlKey || event.metaKey, false);
      }}
      onDoubleClick={event => {
        const point = pointFromEvent(event);
        if (point && !dragged.current && !props.disabled && !props.picking) props.onEdit(point);
      }}/>
    <div className="column-headings" style={{ left: HEADER_WIDTH, height: HEADER_HEIGHT }}>
      {widths.slice(0, props.view.width).map((width, index) => {
        const column = firstColumn + index;
        const label = tr(`第 ${column} 列`, `Column ${column}`);
        const pressed = props.areas.some(area => {
          const [left, top, right, bottom] = bounds(area);
          return top === 1 && bottom === MAX_COORDINATE && column >= left && column <= right;
        });
        return <div className="column-heading" key={column} style={{ left: starts[index] - offsetX, width }}>
          <button type="button" aria-label={label} aria-pressed={pressed} disabled={props.disabled}
            onClick={event => props.onHeader("column", column, event.ctrlKey || event.metaKey)}>{column}</button>
          <HeaderResize axis="column" index={column} zoom={props.zoom} disabled={props.disabled}
            size={props.columnWidths?.[column] ?? DEFAULT_WIDTH} onResize={props.onColumnWidth}/>
        </div>;
      })}
    </div>
    <div className="row-headings" style={{ top: HEADER_HEIGHT, width: HEADER_WIDTH }}>
      {Array.from({ length: props.view.height }, (_, index) => {
        const row = firstRow + index;
        const pressed = props.areas.some(area => {
          const [left, top, right, bottom] = bounds(area);
          return left === 1 && right === MAX_COORDINATE && row >= top && row <= bottom;
        });
        return <div className="row-heading" key={row} style={{ top: rowStarts[index] - offsetY, height: heights[index] }}>
          <button type="button" aria-label={tr(`第 ${row} 行`, `Row ${row}`)} aria-pressed={pressed} disabled={props.disabled}
            onClick={event => props.onHeader("row", row, event.ctrlKey || event.metaKey)}>{row}</button>
          <HeaderResize axis="row" index={row} zoom={props.zoom} disabled={props.disabled}
            size={rowHeight(row)} onReset={() => props.onRowHeight(row)} onResize={props.onRowHeight}/>
        </div>;
      })}
    </div>
    {edit && editColumn >= 0 && editColumn < props.view.width && editRow >= 0 && editRow < props.view.height && <input key={cellKey(edit.point)} className="inline-edit" style={style} autoFocus
      aria-label={tr("在单元格内编辑", "Edit in cell")} defaultValue={edit.text} onFocus={event => event.currentTarget.select()}
      onBlur={() => !props.disabled && props.onCancel()}
      onKeyDown={event => {
        if (event.key === "Enter") props.onEnter(event.currentTarget.value);
        if (event.key === "Escape") props.onCancel();
      }}/>}
  </div>;
}

function draw(
  context: CanvasRenderingContext2D, canvas: HTMLCanvasElement,
  size: { width: number; height: number }, props: Props, widths: number[], starts: number[], heights: number[], rowStarts: number[], dx: number, dy: number,
) {
  const css = getComputedStyle(canvas);
  const color = (name: string) => css.getPropertyValue(`--${name}`).trim();
  const colors = Object.fromEntries(["surface", "header", "line", "text", "muted", "blue", "blue-strong", "subtle", "range", "program", "blue-soft"].map(name => [name, color(name)]));
  const rect = (x: number, y: number, w: number, h: number, fill: string) => {
    context.fillStyle = fill;
    context.fillRect(x, y, w, h);
  };
  const lineBox = (x: number, y: number, w: number, h: number, stroke: string) => {
    context.strokeStyle = stroke;
    context.strokeRect(x + .5, y + .5, w, h);
  };
  const [left, top] = props.view.origin;
  const data = new Map(props.cells.map(cell => [cellKey([cell.x, cell.y]), cell]));
  const marked = (x: number, y: number) => data.get(cellKey([x, y]))?.marked;
  const font = '"Segoe UI","Noto Sans CJK SC",system-ui,sans-serif';
  context.textBaseline = "middle";
  rect(0, 0, size.width, size.height, colors.surface);
  rect(0, 0, size.width, HEADER_HEIGHT, colors.header);
  rect(0, 0, HEADER_WIDTH, size.height, colors.header);
  for (let row = 0; row <= props.view.height; row++) {
    const py = HEADER_HEIGHT + rowStarts[row] - dy;
    if (py < HEADER_HEIGHT) continue;
    rect(0, py, size.width, 1, colors.line);
  }
  for (let column = 0; column <= props.view.width; column++) {
    const px = HEADER_WIDTH + starts[column] - dx;
    if (px < HEADER_WIDTH) continue;
    rect(px, 0, 1, size.height, colors.line);
  }
  context.textAlign = "center";
  context.font = "12px ui-monospace, monospace";
  context.fillStyle = colors.muted;
  const clip = (x: number, y: number, width: number, height: number) => {
    context.save();
    context.beginPath();
    context.rect(x, y, Math.max(0, width), Math.max(0, height));
    context.clip();
  };
  clip(HEADER_WIDTH, 0, size.width - HEADER_WIDTH, HEADER_HEIGHT);
  for (let column = 0; column < props.view.width; column++) {
    const width = widths[column];
    context.fillText(String(left + column), HEADER_WIDTH + starts[column] + width / 2 - dx, HEADER_HEIGHT / 2, width - 8);
  }
  context.restore();
  clip(0, HEADER_HEIGHT, HEADER_WIDTH, size.height - HEADER_HEIGHT);
  for (let row = 0; row < props.view.height; row++) {
    context.fillText(String(top + row), HEADER_WIDTH / 2, HEADER_HEIGHT + rowStarts[row] + heights[row] / 2 - dy, HEADER_WIDTH - 6);
  }
  context.restore();
  rect(0, HEADER_HEIGHT - 1, size.width, 1, colors.line);
  rect(HEADER_WIDTH - 1, 0, 1, size.height, colors.line);
  clip(HEADER_WIDTH, HEADER_HEIGHT, size.width - HEADER_WIDTH, size.height - HEADER_HEIGHT);
  for (let row = 0; row < props.view.height; row++) {
    for (let column = 0; column < props.view.width; column++) {
      const x = left + column, y = top + row;
      const cw = widths[column], ch = heights[row];
      const px = HEADER_WIDTH + starts[column] - dx, py = HEADER_HEIGHT + rowStarts[row] - dy;
      const cell = data.get(cellKey([x, y]));
      const program = cell?.kind === "program";
      const heading = y === 2 && !!cell?.value;
      const selected = same(props.selected, [x, y]);
      const inRange = props.areas.some(area => includes(area, x, y));
      const fill = cell?.colors?.background ?? (cell?.marked ? colors.range : inRange ? colors["blue-soft"] : program ? colors.program : heading ? colors.subtle : null);
      if (fill) rect(px + 1, py + 1, cw - 1, ch - 1, fill);
      if (inRange && cell?.colors?.background) {
        context.globalAlpha = 0.24;
        rect(px + 1, py + 1, cw - 1, ch - 1, colors.blue);
        context.globalAlpha = 1;
      }
      if (cell?.marked) {
        context.setLineDash([3, 3]);
        context.strokeStyle = colors.blue;
        context.beginPath();
        if (!marked(x - 1, y)) { context.moveTo(px + .5, py); context.lineTo(px + .5, py + ch); }
        if (!marked(x + 1, y)) { context.moveTo(px + cw + .5, py); context.lineTo(px + cw + .5, py + ch); }
        if (!marked(x, y - 1)) { context.moveTo(px, py + .5); context.lineTo(px + cw, py + .5); }
        if (!marked(x, y + 1)) { context.moveTo(px, py + ch + .5); context.lineTo(px + cw, py + ch + .5); }
        context.stroke();
        context.setLineDash([]);
      }
      if (cell && (cell.value || program)) {
        clip(px + 1, py + 1, cw - 1, ch - 1);
        const alignRight = program || cell.kind === "number";
        context.textAlign = alignRight ? "right" : "left";
        context.font = `${heading || program ? "600 " : ""}${Math.round((cell.colors?.font_size ?? 13) * props.zoom / 100)}px ${font}`;
        context.fillStyle = cell.colors?.foreground ?? (program ? colors["blue-strong"] : colors.text);
        const valueLeft = px + (program ? 24 : 8);
        clip(valueLeft, py + 1, px + cw - 8 - valueLeft, ch - 1);
        context.fillText(cell.value, alignRight ? px + cw - 8 : valueLeft, py + ch / 2);
        context.restore();
        if (program) {
          context.textAlign = "left";
          context.font = "italic 15px Georgia, serif";
          const glyph = cell.status === "failed" ? "!" : cell.status === "running" ? "▶" : cell.status === "waiting" ? "…" : "ƒ";
          context.fillText(glyph, px + 8, py + ch / 2);
        }
        context.restore();
      }
      if (selected) {
        context.lineWidth = 2;
        lineBox(px + 1, py + 1, cw - 3, ch - 3, colors.blue);
        context.lineWidth = 1;
      }
    }
  }
  context.restore();
}
