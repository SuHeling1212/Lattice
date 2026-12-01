import { useTranslate } from "./locale";
import { useId, useState, type KeyboardEvent, type PointerEvent } from "react";
import {
  Button, Input, Popover, PopoverSurface, PopoverTrigger, ToolbarButton,
} from "@fluentui/react-components";
import type { CellColors } from "./engine";
import { ChevronDown16Regular, Color16Regular } from "@fluentui/react-icons";

const PALETTE = [
  "#ffffff", "#d9d9d9", "#595959", "#000000", "#c00000", "#ff6600", "#ffd966", "#70ad47",
  "#5b9bd5", "#7030a0", "#fce8e6", "#fce4d6", "#fff2cc", "#e2f0d9", "#deebf7", "#e4dfec",
];
const HEX = /^#[\da-f]{6}$/i;

type Hsv = { hue: number; saturation: number; brightness: number };

const DEFAULT_HSV: Hsv = { hue: 0, saturation: 100, brightness: 100 };
const wheelKeys = {
  ArrowLeft: { hue: -1, saturation: 0 },
  ArrowRight: { hue: 1, saturation: 0 },
  ArrowDown: { hue: 0, saturation: -1 },
  ArrowUp: { hue: 0, saturation: 1 },
};

function roundChannel(value: number) {
  return Math.round(value * 10) / 10;
}

function hexToHsv(hex: string, previousHue = 0): Hsv {
  const [r, g, b] = [1, 3, 5].map(start => parseInt(hex.slice(start, start + 2), 16) / 255);
  const max = Math.max(r, g, b);
  const chroma = max - Math.min(r, g, b);
  let hue = previousHue;
  if (chroma > 0) {
    const sector = max === r ? (g - b) / chroma : max === g ? 2 + (b - r) / chroma : 4 + (r - g) / chroma;
    hue = (sector * 60 + 360) % 360;
  }
  return {
    hue: roundChannel(hue),
    saturation: max === 0 ? 0 : roundChannel(chroma / max * 100),
    brightness: roundChannel(max * 100),
  };
}

function hsvToHex({ hue, saturation, brightness }: Hsv): string {
  const value = brightness / 100;
  const chroma = value * saturation / 100;
  const sector = (hue % 360) / 60;
  const second = chroma * (1 - Math.abs(sector % 2 - 1));
  const rgb = [
    [chroma, second, 0],
    [second, chroma, 0],
    [0, chroma, second],
    [0, second, chroma],
    [second, 0, chroma],
    [chroma, 0, second],
  ][Math.floor(sector)];
  return "#" + rgb.map(channel => Math.round((channel + value - chroma) * 255).toString(16).padStart(2, "0")).join("");
}

type Channel = "background" | "foreground";
type Props = { colors?: CellColors | null; disabled: boolean; onSelect: (channel: Channel, value: string | null) => void };

export function CellColorMenu({ colors, disabled, onSelect }: Props) {
  const tr = useTranslate();
  const wheelHint = useId();
  const [open, setOpen] = useState(false);
  const [channel, setChannel] = useState<Channel>("background");
  const [hex, setHex] = useState("");
  const [hsv, setHsv] = useState(DEFAULT_HSV);
  const label = channel === "background" ? tr("填充色", "Fill color") : tr("文字色", "Text color");
  const value = colors?.[channel];
  function loadColor(color?: string | null) {
    setHex(color ?? "");
    setHsv(color && HEX.test(color) ? hexToHsv(color) : DEFAULT_HSV);
  }

  function pickColor(color: Hsv) {
    setHsv(color);
    setHex(hsvToHex(color));
  }

  function pickWheelPoint(event: PointerEvent<HTMLDivElement>) {
    const bounds = event.currentTarget.getBoundingClientRect();
    const dx = event.clientX - bounds.left - bounds.width / 2;
    const dy = event.clientY - bounds.top - bounds.height / 2;
    const radius = Math.hypot(dx, dy);
    const hue = radius ? (Math.atan2(dx, -dy) * 180 / Math.PI + 360) % 360 : hsv.hue;
    const saturation = Math.min(100, radius / (bounds.width / 2) * 100);
    pickColor({ ...hsv, hue: roundChannel(hue), saturation: roundChannel(saturation) });
  }

  function adjustWheel(event: KeyboardEvent<HTMLDivElement>) {
    const adjustment = wheelKeys[event.key as keyof typeof wheelKeys];
    if (!adjustment || !Object.hasOwn(wheelKeys, event.key)) return;
    event.preventDefault();
    const step = event.shiftKey ? 10 : 1;
    const hue = (hsv.hue + adjustment.hue * step + 360) % 360;
    const saturation = Math.min(100, Math.max(0, hsv.saturation + adjustment.saturation * step));
    pickColor({ ...hsv, hue: roundChannel(hue), saturation: roundChannel(saturation) });
  }

  function editHex(value: string) {
    const color = value.trim();
    setHex(color);
    if (HEX.test(color)) setHsv(hexToHsv(color, hsv.hue));
  }

  const draft = HEX.test(hex) ? hex : undefined;
  const angle = hsv.hue * Math.PI / 180;
  const markerRadius = hsv.saturation / 2;
  const brightColor = hsvToHex({ ...hsv, brightness: 100 });

  function apply(color: string | null) {
    setOpen(false);
    onSelect(channel, color);
  }
  return <Popover open={open} onOpenChange={(_, data) => {
    if (data.open) loadColor(value);
    setOpen(data.open);
  }} positioning="below-start">
    <PopoverTrigger disableButtonEnhancement>
      <ToolbarButton className="action-menu-trigger" aria-expanded={open} disabled={disabled} icon={<Color16Regular/>}>
        {tr("颜色", "Colors")}<ChevronDown16Regular aria-hidden="true"/>
      </ToolbarButton>
    </PopoverTrigger>
    <PopoverSurface aria-label={tr("单元格颜色", "Cell colors")} className="cell-palette">
      <div className="cell-palette-custom">
        {(["background", "foreground"] as const).map(key =>
          <Button type="button" key={key} size="small" aria-pressed={channel === key}
            appearance={channel === key ? "primary" : "secondary"} onClick={() => {
              setChannel(key);
              loadColor(colors?.[key]);
            }}>{key === "background" ? tr("填充色", "Fill color") : tr("文字色", "Text color")}</Button>)}
      </div>
      <div className="cell-palette-grid">
        {PALETTE.map(color => <button type="button" className="cell-swatch" key={color}
          aria-label={`${label} ${color}`} aria-pressed={value?.toLowerCase() === color}
          style={{ backgroundColor: color }} onClick={() => apply(color)}/>)}
      </div>
      <div className="cell-color-wheel" tabIndex={0} role="group"
        aria-label={tr("色轮", "Color wheel")} aria-describedby={wheelHint}
        onPointerDown={event => {
          if (!event.isPrimary || event.button !== 0) return;
          event.currentTarget.focus({ preventScroll: true });
          event.currentTarget.setPointerCapture(event.pointerId);
          pickWheelPoint(event);
        }}
        onPointerMove={event => {
          if (event.currentTarget.hasPointerCapture(event.pointerId)) pickWheelPoint(event);
        }}
        onKeyDown={adjustWheel}>
        <span className="cell-color-wheel-shade" aria-hidden="true" style={{ opacity: 1 - hsv.brightness / 100 }}/>
        <span className="cell-color-wheel-marker" aria-hidden="true"
          style={{
            left: `${50 + Math.sin(angle) * markerRadius}%`,
            top: `${50 - Math.cos(angle) * markerRadius}%`,
            backgroundColor: hsvToHex(hsv),
          }}/>
        <span id={wheelHint} className="cell-color-wheel-hint">
          {tr(
            `色相 ${hsv.hue}°，饱和度 ${hsv.saturation}%。左右键调色相，上下键调饱和度。`,
            `Hue ${hsv.hue}°, saturation ${hsv.saturation}%. Use left and right for hue, up and down for saturation.`,
          )}
        </span>
      </div>
      <label className="cell-color-slider">
        <span>{tr("明度", "Brightness")}</span>
        <span aria-hidden="true">{hsv.brightness}%</span>
        <input type="range" min={0} max={100} step={0.1} value={hsv.brightness}
          aria-label={tr("明度", "Brightness")} aria-valuetext={`${hsv.brightness}%`}
          style={{ backgroundImage: `linear-gradient(to right, #000, ${brightColor})` }}
          onChange={event => pickColor({ ...hsv, brightness: event.currentTarget.valueAsNumber })}/>
      </label>
      <form className="cell-palette-custom" onSubmit={event => {
        event.preventDefault();
        if (draft) apply(draft);
      }}>
        <span aria-hidden="true" className="cell-color-preview" style={{ backgroundColor: draft }}/>
        <Input size="small" aria-label={tr(`${label}十六进制值`, `${label} hex value`)} placeholder="#RRGGBB"
          value={hex} maxLength={7} onChange={(_, data) => editHex(data.value)}/>
        <Button size="small" type="submit" disabled={!draft}>{tr("应用", "Apply")}</Button>
      </form>
      <Button size="small" appearance="subtle" disabled={!value} onClick={() => apply(null)}>{tr("恢复默认", "Reset to default")}</Button>
    </PopoverSurface>
  </Popover>;
}
