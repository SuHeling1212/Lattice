import { createContext, useContext } from "react";

export type Locale = "zh-CN" | "en";
export type Translate = (zh: string, en: string) => string;

export const translate: Record<Locale, Translate> = {
  "zh-CN": zh => zh,
  en: (_, en) => en,
};

export const LocaleContext = createContext<Locale>("zh-CN");
export const useTranslate = () => translate[useContext(LocaleContext)];

export function initialLocale(): Locale {
  try {
    const preference = localStorage.getItem("lattice.locale");
    if (preference === "en" || preference === "zh-CN") return preference;
  } catch { /* Use the default when storage is unavailable. */ }
  return "zh-CN";
}

const errorKinds: Record<string, readonly [string, string]> = {
  Syntax: ["语法错误", "Syntax error"],
  UnknownName: ["未知名称", "Unknown name"],
  UnknownMethod: ["未知方法", "Unknown method"],
  TypeError: ["类型错误", "Type error"],
  InvalidCoordinate: ["无效坐标", "Invalid coordinates"],
  DivisionByZero: ["除以零", "Division by zero"],
  ProtectedProgram: ["程序单元格受保护", "Protected program cell"],
  InvalidProgramState: ["程序状态无效", "Invalid program state"],
  ResourceLimit: ["超出资源限制", "Resource limit exceeded"],
  DependencyCycle: ["循环依赖", "Dependency cycle"],
  ReactiveWrite: ["响应式程序写入受限", "Write restricted in reactive programs"],
  LinkCycle: ["循环链接", "Link cycle"],
  PrivateMember: ["访问了私有成员", "Private member access"],
  HostUnavailable: ["宿主功能不可用", "Host feature unavailable"],
  WorkflowTimeout: ["工作流超时", "Workflow timed out"],
  WorkflowDeadlock: ["工作流死锁", "Workflow deadlock"],
  WorkflowConflict: ["工作流冲突", "Workflow conflict"],
  Network: ["网络错误", "Network error"],
  InvalidJson: ["JSON 无效", "Invalid JSON"],
  Bridge: ["内核通信错误", "Engine communication error"],
};

const errorDetails: Record<string, readonly [string, string]> = {
  "无效的导出选区": ["无效的导出选区", "Invalid export selection"],
  "导出范围超过 20,000 格，请缩小选区": ["导出范围超过 20,000 格，请缩小选区", "Select a smaller export range of at most 20,000 cells"],
  "导出内容超过 4 MiB，请缩小选区": ["导出内容超过 4 MiB，请缩小选区", "Select a smaller range to keep the export under 4 MiB"],
  "当前内容无法转换为所选类型": ["当前内容无法转换为所选类型", "These contents cannot be converted to the selected type"],
  "布尔值填写 true 或 false": ["布尔值填写 true 或 false", "Enter true or false for a Boolean value"],
  "分母不能为 0": ["分母不能为 0", "The denominator cannot be zero"],
  "cannot divide by zero": ["分母不能为 0", "The denominator cannot be zero"],
};

export function errorDetail(message: string, tr: Translate) {
  const labels = Object.hasOwn(errorDetails, message) && errorDetails[message];
  return labels ? tr(...labels) : message;
}

export function errorLabel(kind: string, message: string, tr: Translate) {
  const labels = Object.hasOwn(errorKinds, kind) && errorKinds[kind];
  return `${labels ? tr(...labels) : kind} · ${errorDetail(message, tr)}`;
}
