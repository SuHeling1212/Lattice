import { useTranslate } from "./locale";
import { useRef } from "react";

type Props = {
  axis: "row" | "column";
  index: number;
  size: number;
  onReset?: () => void;
  zoom: number;
  disabled: boolean;
  onResize: (index: number, size: number) => void;
};

export const DEFAULT_WIDTH = 94;
export const DEFAULT_HEIGHT = 31;

export function HeaderResize({ axis, index, size, zoom, disabled, onResize, onReset }: Props) {
  const tr = useTranslate();
  const drag = useRef<{ coordinate: number; size: number } | null>(null);
  const column = axis === "column";
  const min = column ? 48 : 20;
  const max = column ? 600 : 240;
  const original = column ? DEFAULT_WIDTH : DEFAULT_HEIGHT;
  const label = column ? tr(`调整第 ${index} 列宽度`, `Resize column ${index}`) : tr(`调整第 ${index} 行高度`, `Resize row ${index}`);
  const update = (value: number) => onResize(index, Math.round(Math.min(max, Math.max(min, value))));
  const reset = onReset ?? (() => update(original));
  const increase = column ? "ArrowRight" : "ArrowDown";
  const decrease = column ? "ArrowLeft" : "ArrowUp";

  return <div className="header-resize" role="separator" tabIndex={disabled ? -1 : 0}
    aria-label={label} aria-orientation={column ? "vertical" : "horizontal"}
    aria-valuemin={min} aria-valuemax={max} aria-valuenow={size}
    onPointerDown={event => {
      if (disabled || event.button !== 0) return;
      event.currentTarget.setPointerCapture(event.pointerId);
      drag.current = { coordinate: column ? event.clientX : event.clientY, size };
    }}
    onPointerMove={event => {
      if (!drag.current || disabled) return;
      const coordinate = column ? event.clientX : event.clientY;
      update(drag.current.size + (coordinate - drag.current.coordinate) * 100 / zoom);
    }}
    onLostPointerCapture={() => { drag.current = null; }}
    onDoubleClick={() => { if (!disabled) reset(); }}
    onKeyDown={event => {
      if (disabled || ![increase, decrease, "Home"].includes(event.key)) return;
      event.preventDefault();
      if (event.key === "Home") reset();
      else update(size + (event.key === increase ? 8 : -8));
    }}/>;
}
