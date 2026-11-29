import { errorDetail, useTranslate } from "./locale";
import { createPortal } from "react-dom";
import { useEffect, useState } from "react";
import {
  Button, Checkbox, Dialog, DialogActions, DialogBody, DialogContent, DialogSurface, DialogTitle, Field, Select,
} from "@fluentui/react-components";
import { dispatch, type Point, type PrintSheet, type View } from "./engine";
import { bounds, type Area } from "./grid";

const PAPER = { A4: [210, 297], A3: [297, 420], Letter: [215.9, 279.4] };
const COLUMN_MM = 30;
const ROW_HEADER_MM = 14;

type PrintSettings = {
  availableWidth: number;
  fitWidth: boolean;
  gridlines: boolean;
  coordinates: boolean;
  repeatFirstRow: boolean;
};

function SheetTables({ sheet, settings }: { sheet: PrintSheet; settings: PrintSettings }) {
  const { availableWidth, fitWidth, gridlines, coordinates, repeatFirstRow } = settings;
  const [left, top, right, bottom] = sheet.bounds;
  const cells = new Map(sheet.cells.map(([x, y, text, colors]) => [`${x},${y}`, { text, colors }]));
  const columnCount = right - left + 1;
  const rowWidth = coordinates ? ROW_HEADER_MM : 0;
  const perPage = fitWidth ? columnCount : Math.floor((availableWidth - rowWidth) / COLUMN_MM);
  const scale = Math.min(1, (availableWidth - rowWidth) / (Math.min(columnCount, perPage) * COLUMN_MM));
  const pages = Array.from({ length: Math.ceil(columnCount / perPage) }, (_, page) => {
    const start = left + page * perPage;
    return Array.from({ length: Math.min(perPage, right - start + 1) }, (_, i) => start + i);
  });
  const rows = Array.from({ length: bottom - top + 1 }, (_, i) => top + i);
  return pages.map(columns => {
    const width = columns.length * COLUMN_MM * scale + rowWidth;
    const renderRow = (y: number) => <tr key={y}>
      {coordinates && <th scope="row">{y}</th>}
      {columns.map(x => {
        const cell = cells.get(`${x},${y}`);
        return <td key={x} style={cell?.colors ? {
          backgroundColor: cell.colors.background ?? undefined,
          color: cell.colors.foreground ?? undefined,
          fontSize: cell.colors.font_size ? `${cell.colors.font_size * scale}pt` : undefined,
          printColorAdjust: "exact",
        } : undefined}>{cell?.text}</td>;
      })}
    </tr>;
    return <section className="pdf-sheet-band" key={columns[0]}>
      <table className="pdf-sheet-table" data-gridlines={gridlines}
        style={{ width: `${width}mm`, fontSize: `${10 * scale}pt` }}>
        <colgroup>
          {coordinates && <col style={{ width: `${rowWidth}mm` }}/>}
          {columns.map(x => <col key={x}/>)}
        </colgroup>
        {(coordinates || repeatFirstRow) && <thead>
          {coordinates && <tr><th/>{columns.map(x => <th scope="col" key={x}>{x}</th>)}</tr>}
          {repeatFirstRow && renderRow(top)}
        </thead>}
        <tbody>{(repeatFirstRow ? rows.slice(1) : rows).map(renderRow)}</tbody>
      </table>
    </section>;
  });
}

type Props = { sheetId: number; view: View; selected: Point; areas: Area[]; onClose: () => void };

export function PdfExport({ sheetId, view, selected, areas, onClose }: Props) {
  const tr = useTranslate();
  const [scope, setScope] = useState("sheet");
  const [paper, setPaper] = useState<keyof typeof PAPER>("A4");
  const [landscape, setLandscape] = useState(false);
  const [margin, setMargin] = useState(15);
  const [fitWidth, setFitWidth] = useState(false);
  const [gridlines, setGridlines] = useState(true);
  const [coordinates, setCoordinates] = useState(false);
  const [repeatFirstRow, setRepeatFirstRow] = useState(false);
  const [preview, setPreview] = useState<{ scope: string; sheet?: PrintSheet; error?: string }>();
  const current = preview?.scope === scope ? preview : undefined;
  const [width, height] = landscape ? [...PAPER[paper]].reverse() : PAPER[paper];
  const settings = { availableWidth: width - 2 * margin, fitWidth, gridlines, coordinates, repeatFirstRow };
  const tooWide = current?.sheet && fitWidth &&
    (current.sheet.bounds[2] - current.sheet.bounds[0] + 1) * COLUMN_MM * 0.5 >
      settings.availableWidth - (coordinates ? ROW_HEADER_MM : 0);

  useEffect(() => {
    let active = true;
    setPreview(undefined);
    const printAreas = scope === "selection" ? (areas.length ? areas : [[selected, selected] as Area]).map(bounds) : [];
    dispatch({ ...view, action: "print_sheet", selected, areas: printAreas }, sheetId).then(
      response => {
        if (active) setPreview({ scope, sheet: response.sheet, error: response.error ? errorDetail(response.error.message, tr) : undefined });
      },
      () => {
        if (active) setPreview({ scope, error: tr("无法读取工作表，请重新打开导出窗口。", "Could not read the worksheet. Reopen the export dialog and try again.") });
      },
    );
    return () => { active = false; };
  }, [sheetId, scope, areas, selected, view]);

  return <>
    <Dialog open onOpenChange={(_, data) => { if (!data.open) onClose(); }}>
      <DialogSurface className="pdf-dialog">
        <DialogBody>
          <DialogTitle>{tr("导出为 PDF", "Export as PDF")}</DialogTitle>
          <DialogContent className="pdf-content">
            <div className="pdf-options">
              <Field label={tr("导出范围", "Export range")}><Select value={scope} onChange={(_, data) => setScope(data.value)}>
                <option value="sheet">{tr("当前工作表", "Current worksheet")}</option><option value="selection">{tr("当前选区", "Current selection")}</option>
              </Select></Field>
              <Field label={tr("纸张", "Paper")}><Select value={paper} onChange={(_, data) => setPaper(data.value as keyof typeof PAPER)}>
                {Object.keys(PAPER).map(size => <option key={size} value={size}>{size === "Letter" ? tr("信纸", "Letter") : size}</option>)}
              </Select></Field>
              <Field label={tr("方向", "Orientation")}><Select value={String(landscape)} onChange={(_, data) => setLandscape(data.value === "true")}>
                <option value="false">{tr("纵向", "Portrait")}</option><option value="true">{tr("横向", "Landscape")}</option>
              </Select></Field>
              <Field label={tr("边距", "Margins")}><Select value={String(margin)} onChange={(_, data) => setMargin(Number(data.value))}>
                <option value="8">{tr("窄", "Narrow")}</option><option value="15">{tr("普通", "Normal")}</option><option value="22">{tr("宽", "Wide")}</option>
              </Select></Field>
              <Field label={tr("缩放", "Scaling")}><Select value={String(fitWidth)} onChange={(_, data) => setFitWidth(data.value === "true")}>
                <option value="false">{tr("原始大小，按页分列", "Actual size, split columns across pages")}</option><option value="true">{tr("所有列缩放到一页宽", "Fit all columns on one page wide")}</option>
              </Select></Field>
              <Checkbox label={tr("网格线", "Gridlines")} checked={gridlines} onChange={(_, data) => setGridlines(data.checked === true)}/>
              <Checkbox label={tr("行列坐标", "Row and column coordinates")} checked={coordinates} onChange={(_, data) => setCoordinates(data.checked === true)}/>
              <Checkbox label={tr("每页重复导出范围首行", "Repeat the first exported row on every page")} checked={repeatFirstRow} onChange={(_, data) => setRepeatFirstRow(data.checked === true)}/>
            </div>
            <div className="pdf-preview" role="region" aria-label={tr("工作表导出预览", "Worksheet export preview")} tabIndex={0}>
              {current?.error ? <p role="alert">{current.error}</p>
                : tooWide ? <p role="alert">{tr("列数过多，缩放后字号低于 5 磅。请选择按页分列或缩小范围。", "Fitting all columns would shrink text below 5 pt. Split columns across pages or select a smaller range.")}</p>
                : current?.sheet ? <SheetTables sheet={current.sheet} settings={settings}/>
                : <p role="status">{tr("正在读取工作表…", "Reading worksheet…")}</p>}
            </div>
          </DialogContent>
          <DialogActions>
            <Button onClick={onClose}>{tr("取消", "Cancel")}</Button>
            <Button appearance="primary" disabled={!current?.sheet || !!tooWide} onClick={() => window.print()}>{tr("打开打印并保存 PDF", "Print or save as PDF")}</Button>
          </DialogActions>
        </DialogBody>
      </DialogSurface>
    </Dialog>
    {current?.sheet && !tooWide && createPortal(
      <div className="sheet-print-output" aria-hidden="true">
        <style>{`@page { size: ${width}mm ${height}mm; margin: ${margin}mm; }`}</style>
        <SheetTables sheet={current.sheet} settings={settings}/>
      </div>,
      document.body,
    )}
  </>;
}
