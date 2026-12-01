import { Button, Menu, MenuItemRadio, MenuList, MenuPopover, MenuTrigger } from "@fluentui/react-components";
import { ChevronDown16Regular } from "@fluentui/react-icons";
import type { ReactElement } from "react";

type Choice<Value extends string> = {
  value: Value;
  label: string;
  lang?: string;
  disabled?: boolean;
};

type Props<Value extends string> = {
  label: string;
  value: Value;
  options: ReadonlyArray<Choice<Value>>;
  onChange: (value: Value) => void;
  disabled?: boolean;
  icon?: ReactElement;
  showLabel?: boolean;
  displayValue?: string;
  allowReselect?: boolean;
};

export function ChoiceMenu<Value extends string>({
  label, value, options, onChange, disabled, icon, showLabel = true, displayValue, allowReselect,
}: Props<Value>) {
  const selected = options.find(option => option.value === value);
  const text = displayValue ?? selected?.label;
  return <Menu checkedValues={{ choice: [value] }}>
    <MenuTrigger disableButtonEnhancement>
      <Button type="button" size="small" className="choice-trigger" icon={icon} disabled={disabled}
        aria-label={text ? `${label}, ${text}` : label}>
        {showLabel && <span className="choice-label">{label}</span>}
        <span className="choice-value" lang={selected?.lang}>{text}</span>
        <ChevronDown16Regular className="choice-chevron" aria-hidden="true"/>
      </Button>
    </MenuTrigger>
    <MenuPopover className="choice-popover">
      <MenuList aria-label={label}>
        {options.map(option => <MenuItemRadio key={option.value} name="choice" value={option.value}
          lang={option.lang} disabled={option.disabled}
          onClick={() => { if (option.value !== value || allowReselect) onChange(option.value); }}>
          {option.label}
        </MenuItemRadio>)}
      </MenuList>
    </MenuPopover>
  </Menu>;
}
