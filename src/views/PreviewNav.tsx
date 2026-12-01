import { showWindow } from "../api";
import type { WindowKind } from "../defaults";

const ITEMS: Array<{ kind: WindowKind; label: string }> = [
  { kind: "translate", label: "翻译" },
  { kind: "settings", label: "设置" },
  { kind: "overlay", label: "浮层" },
  { kind: "inplace", label: "原位" },
  { kind: "traymenu", label: "菜单" },
  { kind: "todo", label: "待办" },
  { kind: "radial", label: "环形" },
  { kind: "main", label: "菜单栏" },
];

export function PreviewNav({ current }: { current: WindowKind }) {
  return (
    <nav className="preview-nav" aria-label="窗口预览">
      <span>浏览器预览</span>
      {ITEMS.map((item) => (
        <button
          key={item.kind}
          type="button"
          className={item.kind === current ? "current" : undefined}
          aria-current={item.kind === current ? "page" : undefined}
          onClick={() => void showWindow(item.kind)}
        >
          {item.label}
        </button>
      ))}
    </nav>
  );
}
