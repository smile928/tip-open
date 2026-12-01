import { useMemo, useRef, useState } from "react";
import {
  addDays,
  diffDays,
  fromYmd,
  weekStartOf,
  ymd,
  type Project,
  type Todo,
  type TodoPrefs,
  type TodoRepeat,
} from "../../todo";
import { ChevronIcon, CloseIcon, HourglassIcon, TrashIcon } from "../icons";

/** Project colours; the same hue reads on the light and the dark panel. */
export const HUES: Record<string, string> = {
  purple: "#7f77dd",
  teal: "#1d9e75",
  coral: "#d85a30",
  blue: "#378add",
  amber: "#ba7517",
  pink: "#d4537e",
  green: "#639922",
  gray: "#888780",
};

export function hueOf(projects: Project[], name: string): string {
  const project = projects.find((item) => item.name === name);
  return HUES[project?.color ?? ""] ?? HUES.gray;
}

export function ProjectChip({ projects, name }: { projects: Project[]; name: string }) {
  if (!name) return null;
  const hue = hueOf(projects, name);
  return (
    <span className="todo-chip" style={{ color: `color-mix(in srgb, ${hue} 55%, white)`, background: `color-mix(in srgb, ${hue} 26%, transparent)` }}>
      {name}
    </span>
  );
}

// ---- calendar ----

export function Calendar({
  value,
  today,
  weekStart,
  onPick,
}: {
  value: string;
  today: string;
  weekStart: number;
  onPick: (value: string) => void;
}) {
  const [month, setMonth] = useState(() => (value || today).slice(0, 7));
  const first = `${month}-01`;
  const gridStart = weekStartOf(first, weekStart);
  const days = Array.from({ length: 42 }, (_, index) => addDays(gridStart, index));
  const heads = Array.from({ length: 7 }, (_, index) => "日一二三四五六"[(weekStart + index) % 7]);
  const shift = (step: number) => {
    const date = fromYmd(first);
    setMonth(ymd(new Date(date.getFullYear(), date.getMonth() + step, 1)).slice(0, 7));
  };
  const [year, mon] = month.split("-").map(Number);
  return (
    <div className="todo-cal">
      <div className="todo-cal-head">
        <button type="button" className="todo-icon-btn" aria-label="上个月" onClick={() => shift(-1)}>
          <ChevronIcon size={14} />
        </button>
        <span>
          {year}年{mon}月
        </span>
        <button type="button" className="todo-icon-btn" aria-label="下个月" onClick={() => shift(1)}>
          <ChevronIcon size={14} />
        </button>
      </div>
      <div className="todo-cal-grid">
        {heads.map((head) => (
          <span key={head} className="todo-cal-dow">
            {head}
          </span>
        ))}
        {days.map((day) => (
          <button
            key={day}
            type="button"
            className={[
              "todo-cal-day",
              day.slice(0, 7) !== month ? "is-out" : "",
              day === today ? "is-today" : "",
              day === value ? "is-on" : "",
            ].join(" ")}
            onClick={() => onPick(day)}
          >
            {Number(day.slice(8))}
          </button>
        ))}
      </div>
    </div>
  );
}

// ---- inline editor ----

const PRIORITIES = [
  { value: 0, label: "无" },
  { value: 1, label: "低" },
  { value: 2, label: "中" },
  { value: 3, label: "高" },
];

const REPEATS: Array<{ value: TodoRepeat; label: string }> = [
  { value: "none", label: "不重复" },
  { value: "daily", label: "每天" },
  { value: "weekdays", label: "工作日" },
  { value: "weekly", label: "每周" },
  { value: "monthly", label: "每月" },
];

export function Editor({
  item,
  projects,
  today,
  weekStart,
  onPatch,
  onDelete,
  onAddProject,
}: {
  item: Todo;
  projects: Project[];
  today: string;
  weekStart: number;
  onPatch: (patch: Partial<Todo>) => void;
  onDelete: () => void;
  onAddProject: (name: string) => void;
}) {
  const [picking, setPicking] = useState<"" | "start" | "due">("");
  const [newProject, setNewProject] = useState("");
  const dateLabel = (value: string) => {
    if (!value) return "未设置";
    const date = fromYmd(value);
    return `${date.getMonth() + 1}月${date.getDate()}日`;
  };
  const pick = (field: "start" | "due", value: string) => {
    const patch: Partial<Todo> = { [field]: value };
    if (field === "start" && item.due && value && value > item.due) patch.due = value;
    if (field === "due" && item.start && value && value < item.start) patch.start = value;
    onPatch(patch);
    setPicking("");
  };
  return (
    <div className="todo-editor" onClick={(event) => event.stopPropagation()}>
      <input
        className="todo-editor-title"
        value={item.title}
        placeholder="待办内容"
        onChange={(event) => onPatch({ title: event.target.value })}
      />
      <div className="todo-field">
        <span className="todo-field-label">日期</span>
        <div className="todo-chips">
          <button type="button" className={picking === "start" ? "todo-pill is-on" : "todo-pill"} onClick={() => setPicking(picking === "start" ? "" : "start")}>
            开始 {dateLabel(item.start)}
          </button>
          <button type="button" className={picking === "due" ? "todo-pill is-on" : "todo-pill"} onClick={() => setPicking(picking === "due" ? "" : "due")}>
            截止 {dateLabel(item.due)}
          </button>
          <input
            className="todo-time"
            value={item.dueTime}
            placeholder="时间"
            maxLength={5}
            onChange={(event) => {
              const value = event.target.value.replace("：", ":");
              if (/^\d{0,2}(:\d{0,2})?$/.test(value)) onPatch({ dueTime: value });
            }}
            onBlur={() => {
              const match = /^(\d{1,2}):?(\d{2})?$/.exec(item.dueTime);
              if (!match) return onPatch({ dueTime: "" });
              const hour = Math.min(23, Number(match[1]));
              const minute = Math.min(59, Number(match[2] ?? 0));
              onPatch({ dueTime: `${String(hour).padStart(2, "0")}:${String(minute).padStart(2, "0")}` });
            }}
          />
        </div>
      </div>
      {picking ? (
        <div className="todo-field-pop">
          <div className="todo-chips">
            {[
              ["今天", today],
              ["明天", addDays(today, 1)],
              ["下周一", addDays(weekStartOf(today, 1), 7)],
            ].map(([label, value]) => (
              <button key={label} type="button" className="todo-pill" onClick={() => pick(picking, value)}>
                {label}
              </button>
            ))}
            <button type="button" className="todo-pill" onClick={() => pick(picking, "")}>
              清除
            </button>
          </div>
          <Calendar value={item[picking]} today={today} weekStart={weekStart} onPick={(value) => pick(picking, value)} />
        </div>
      ) : null}
      <div className="todo-field">
        <span className="todo-field-label">项目</span>
        <div className="todo-chips">
          <button type="button" className={!item.project ? "todo-pill is-on" : "todo-pill"} onClick={() => onPatch({ project: "" })}>
            无
          </button>
          {projects.map((project) => (
            <button
              key={project.name}
              type="button"
              className={item.project === project.name ? "todo-pill is-on" : "todo-pill"}
              onClick={() => onPatch({ project: project.name })}
            >
              <i className="todo-dot" style={{ background: HUES[project.color] ?? HUES.gray }} />
              {project.name}
            </button>
          ))}
          <input
            className="todo-pill-input"
            value={newProject}
            placeholder="+ 新项目"
            onChange={(event) => setNewProject(event.target.value)}
            onKeyDown={(event) => {
              if (event.key !== "Enter" || !newProject.trim()) return;
              onAddProject(newProject.trim());
              onPatch({ project: newProject.trim() });
              setNewProject("");
            }}
          />
        </div>
      </div>
      <div className="todo-field">
        <span className="todo-field-label">优先级</span>
        <div className="todo-seg">
          {PRIORITIES.map((priority) => (
            <button
              key={priority.value}
              type="button"
              className={item.priority === priority.value ? "is-on" : ""}
              data-priority={priority.value}
              onClick={() => onPatch({ priority: priority.value })}
            >
              {priority.label}
            </button>
          ))}
        </div>
      </div>
      <div className="todo-field">
        <span className="todo-field-label">重复</span>
        <div className="todo-seg">
          {REPEATS.map((repeat) => (
            <button
              key={repeat.value}
              type="button"
              className={item.repeat === repeat.value ? "is-on" : ""}
              onClick={() => onPatch({ repeat: repeat.value, due: repeat.value !== "none" && !item.due ? today : item.due })}
            >
              {repeat.label}
            </button>
          ))}
        </div>
      </div>
      <div className="todo-field">
        <span className="todo-field-label">对接人</span>
        <div className="todo-chips">
          <input
            className="todo-pill-input todo-person"
            value={item.person}
            placeholder="谁"
            onChange={(event) => onPatch({ person: event.target.value })}
          />
          <button
            type="button"
            className={item.status === "waiting" ? "todo-pill is-on is-warn" : "todo-pill"}
            onClick={() =>
              onPatch(
                item.status === "waiting"
                  ? { status: "todo", waitingSince: 0 }
                  : { status: "waiting", waitingSince: Date.now() },
              )
            }
          >
            <HourglassIcon size={13} /> 在等对方
          </button>
        </div>
      </div>
      <textarea
        className="todo-notes"
        value={item.notes}
        placeholder="备注、链接、上下文"
        rows={2}
        onChange={(event) => onPatch({ notes: event.target.value })}
      />
      <div className="todo-editor-foot">
        <span className="todo-faint">创建于 {dateLabel(ymd(new Date(item.createdAt || Date.now())))}</span>
        <button type="button" className="todo-text-btn is-danger" onClick={onDelete}>
          <TrashIcon size={14} /> 删除
        </button>
      </div>
    </div>
  );
}

// ---- gantt ----

type Drag = { id: string; mode: "move" | "start" | "end"; x: number; col: number; start: string; due: string };

export function Gantt({
  items,
  projects,
  prefs,
  today,
  onPatch,
  onOpen,
  onPrefs,
}: {
  items: Todo[];
  projects: Project[];
  prefs: TodoPrefs;
  today: string;
  onPatch: (id: string, patch: Partial<Todo>) => void;
  onOpen: (id: string) => void;
  onPrefs: (patch: Partial<TodoPrefs>) => void;
}) {
  const [offset, setOffset] = useState(0);
  const [drag, setDrag] = useState<Drag | null>(null);
  const track = useRef<HTMLDivElement>(null);
  const days = prefs.ganttDays;
  const from = addDays(weekStartOf(today, prefs.weekStart), offset * 7);
  const to = addDays(from, days - 1);
  const columns = Array.from({ length: days }, (_, index) => addDays(from, index));

  const { rows, unscheduled, outside } = useMemo(() => {
    const dated = items.filter((item) => item.due && (item.status !== "done" || (item.doneAt && ymd(new Date(item.doneAt)) >= from)));
    const rows = dated
      .filter((item) => (item.start || item.due) <= to && item.due >= from)
      .sort((a, b) => (a.start || a.due).localeCompare(b.start || b.due) || a.due.localeCompare(b.due));
    return {
      rows,
      unscheduled: items.filter((item) => !item.due && item.status !== "done"),
      outside: dated.length - rows.length,
    };
  }, [items, from, to]);

  const span = (item: Todo) => {
    const start = drag?.id === item.id ? drag.start : item.start || item.due;
    const due = drag?.id === item.id ? drag.due : item.due;
    return { start, due };
  };

  const begin = (event: React.PointerEvent, item: Todo, mode: Drag["mode"]) => {
    event.preventDefault();
    event.stopPropagation();
    const width = track.current?.getBoundingClientRect().width ?? 1;
    (event.target as HTMLElement).setPointerCapture(event.pointerId);
    setDrag({ id: item.id, mode, x: event.clientX, col: width / days, start: item.start || item.due, due: item.due });
  };
  const move = (event: React.PointerEvent, item: Todo) => {
    if (!drag || drag.id !== item.id) return;
    const shift = Math.round((event.clientX - drag.x) / drag.col);
    const start0 = item.start || item.due;
    let start = start0;
    let due = item.due;
    if (drag.mode === "move") {
      start = addDays(start0, shift);
      due = addDays(item.due, shift);
    } else if (drag.mode === "start") {
      start = addDays(start0, shift);
      if (start > due) start = due;
    } else {
      due = addDays(item.due, shift);
      if (due < start) due = start;
    }
    if (start !== drag.start || due !== drag.due) setDrag({ ...drag, start, due });
  };
  const end = (item: Todo) => {
    if (!drag || drag.id !== item.id) return;
    const moved = drag.start !== (item.start || item.due) || drag.due !== item.due;
    if (moved) onPatch(item.id, { start: drag.start === drag.due && !item.start ? "" : drag.start, due: drag.due });
    else if (drag.mode === "move") onOpen(item.id);
    setDrag(null);
  };

  const label = (value: string) => {
    const date = fromYmd(value);
    return `${date.getMonth() + 1}/${date.getDate()}`;
  };

  return (
    <div className="todo-gantt">
      <div className="todo-gantt-bar">
        <button type="button" className="todo-icon-btn is-flip" aria-label="上一周" onClick={() => setOffset(offset - 1)}>
          <ChevronIcon size={14} />
        </button>
        <span className="todo-gantt-range">
          {label(from)} – {label(to)}
        </span>
        <button type="button" className="todo-icon-btn" aria-label="下一周" onClick={() => setOffset(offset + 1)}>
          <ChevronIcon size={14} />
        </button>
        {offset !== 0 ? (
          <button type="button" className="todo-text-btn" onClick={() => setOffset(0)}>
            本周
          </button>
        ) : null}
        <span className="todo-spacer" />
        <div className="todo-seg is-small">
          {[7, 14].map((value) => (
            <button key={value} type="button" className={days === value ? "is-on" : ""} onClick={() => onPrefs({ ganttDays: value })}>
              {value === 7 ? "1 周" : "2 周"}
            </button>
          ))}
        </div>
      </div>
      <div className={days > 7 ? "todo-gantt-grid is-dense" : "todo-gantt-grid"} style={{ ["--days" as string]: days }}>
        <div className="todo-gantt-head">
          <span />
          <div className="todo-gantt-cols" ref={track}>
            {columns.map((day) => (
              <span key={day} className={day === today ? "is-today" : fromYmd(day).getDay() % 6 === 0 ? "is-weekend" : ""}>
                <b>{"日一二三四五六"[fromYmd(day).getDay()]}</b>
                {Number(day.slice(8))}
              </span>
            ))}
          </div>
        </div>
        <div className="todo-gantt-body">
          {columns.includes(today) ? (
            <i className="todo-gantt-now" style={{ ["--col" as string]: diffDays(from, today) }} />
          ) : null}
          {rows.map((item) => {
            const { start, due } = span(item);
            const first = Math.max(0, diffDays(from, start));
            const last = Math.min(days - 1, diffDays(from, due));
            const hue = hueOf(projects, item.project);
            const late = item.status !== "done" && item.due < today;
            return (
              <div key={item.id} className="todo-gantt-row">
                <button type="button" className={item.status === "done" ? "todo-gantt-name is-done" : "todo-gantt-name"} title={item.title} onClick={() => onOpen(item.id)}>
                  {item.title}
                </button>
                <div className="todo-gantt-lane">
                  <div
                    className={["todo-gantt-span", item.status === "done" ? "is-done" : "", late ? "is-late" : "", drag?.id === item.id ? "is-drag" : ""].join(" ")}
                    style={{ gridColumn: `${first + 1} / ${last + 2}`, ["--hue" as string]: hue }}
                    title={`${item.title}\n${label(start)} – ${label(due)}`}
                    onPointerDown={(event) => begin(event, item, "move")}
                    onPointerMove={(event) => move(event, item)}
                    onPointerUp={() => end(item)}
                    onPointerCancel={() => setDrag(null)}
                  >
                    {start >= from ? <i className="todo-gantt-grab is-start" onPointerDown={(event) => begin(event, item, "start")} /> : null}
                    <span>{item.status === "waiting" ? <HourglassIcon size={11} /> : null}{item.title}</span>
                    {due <= to ? <i className="todo-gantt-grab is-end" onPointerDown={(event) => begin(event, item, "end")} /> : null}
                  </div>
                </div>
              </div>
            );
          })}
          {rows.length === 0 ? <p className="todo-empty-line">这段时间没有排期。在清单里给待办设上日期，或输入「周一到周三 联调」。</p> : null}
        </div>
      </div>
      {outside > 0 ? <p className="todo-faint todo-gantt-note">还有 {outside} 项不在这段时间内</p> : null}
      {unscheduled.length ? (
        <div className="todo-gantt-unscheduled">
          <span className="todo-section-title">未排期 · {unscheduled.length}</span>
          {unscheduled.slice(0, 8).map((item) => (
            <button key={item.id} type="button" className="todo-gantt-pending" onClick={() => onPatch(item.id, { due: today })} title="排到今天">
              <span>{item.title}</span>
              <em>排到今天</em>
            </button>
          ))}
        </div>
      ) : null}
    </div>
  );
}

// ---- sheets ----

export function Sheet({ title, onClose, children }: { title: string; onClose: () => void; children: React.ReactNode }) {
  return (
    <div className="todo-sheet" role="dialog" aria-label={title}>
      <div className="todo-sheet-head">
        <span>{title}</span>
        <button type="button" className="todo-icon-btn close-button" aria-label="关闭" onClick={onClose}>
          <CloseIcon size={16} />
        </button>
      </div>
      <div className="todo-sheet-body">{children}</div>
    </div>
  );
}
