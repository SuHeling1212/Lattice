import { useRef } from "react";

type Props = {
  label: string;
  orientation: "vertical" | "horizontal";
  value: number;
  min: number;
  max: number;
  onResize: (value: number) => void;
};

export function ResizeHandle({ label, orientation, value, min, max, onResize }: Props) {
  const drag = useRef<{ point: number; size: number } | undefined>(undefined);
  const vertical = orientation === "vertical";
  const setSize = (size: number) => onResize(Math.round(Math.min(max, Math.max(min, size))));
  return <div className="panel-resize" role="separator" tabIndex={0}
    aria-label={label} aria-orientation={orientation} aria-valuemin={min} aria-valuemax={max}
    aria-valuenow={Math.min(max, Math.max(min, value))}
    onPointerDown={event => {
      if (event.button !== 0) return;
      event.currentTarget.setPointerCapture(event.pointerId);
      drag.current = { point: vertical ? event.clientX : event.clientY, size: Math.min(max, Math.max(min, value)) };
    }}
    onPointerMove={event => {
      if (!drag.current) return;
      setSize(drag.current.size + drag.current.point - (vertical ? event.clientX : event.clientY));
    }}
    onLostPointerCapture={() => { drag.current = undefined; }}
    onKeyDown={event => {
      const smaller = vertical ? "ArrowRight" : "ArrowDown";
      const larger = vertical ? "ArrowLeft" : "ArrowUp";
      if (![smaller, larger, "Home", "End"].includes(event.key)) return;
      event.preventDefault();
      setSize(event.key === "Home" ? min : event.key === "End" ? max : value + (event.key === larger ? 16 : -16));
    }}/>
}
