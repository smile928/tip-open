import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { flushSync } from "react-dom";
import {
  copyText,
  errorMessage,
  isTauri,
  loadConfig,
  onConfigChanged,
  showWindow,
  todoHide,
  todoShadow,
  todoReveal,
  onTodosReload,
  todoLoad,
  todoResize,
  todoSave,
} from "../api";
import {
  PROJECT_COLORS,
  blankTodo,
  complete,
  dueLabel,
  fromYmd,
  listSections,
  offWorkLabel,
  parseQuickAdd,
  stats,
  todaySections,
  weekdayName,
  weeklyReport,
  ymd,
  type GroupBy,
  type Section,
  type SortBy,
  type Todo,
  type TodoPrefs,
  type TodoStore,
  type TodoView as ViewName,
} from "../todo";
import {
  CheckIcon,
  CloseIcon,
  CopyIcon,
  GearIcon,
  GripIcon,
  HourglassIcon,
  PinIcon,
  PlusIcon,
  RepeatIcon,
  ReportIcon,
  SlidersIcon,
} from "./icons";
import { Keys } from "./keys";
import { Editor, Gantt, HUES, ProjectChip, Sheet } from "./todo/parts";

const SLIDE_IN_MS = 220;
const SLIDE_OUT_MS = 200;

/**
 * out: off to the right (and sliding there when closing).
 * paint: in place but nearly invisible, so WebKit paints all of it.
 * start: off to the right again, instantly, with the paint kept.
 * in: sliding in, or in place.
 */
type Phase = "out" | "paint" | "start" | "in";


/** Run `then` once the page is visible and has put frames out. */
function whenRendering(then: () => void) {
  const frames = () => requestAnimationFrame(() => requestAnimationFrame(then));
  if (document.visibilityState === "visible") {
    frames();
    return;
  }
  const onVisible = () => {
    if (document.visibilityState !== "visible") return;
    document.removeEventListener("visibilitychange", onVisible);
    frames();
  };
  document.addEventListener("visibilitychange", onVisible);
}
const WIDTHS = [
  { value: 340, label: "窄" },
  { value: 380, label: "标准" },
  { value: 440, label: "宽" },
];
const VIEWS: Array<{ value: ViewName; label: string }> = [
  { value: "today", label: "今天" },
  { value: "list", label: "清单" },
  { value: "gantt", label: "甘特" },
];
const GROUPS: Array<{ value: GroupBy; label: string }> = [
  { value: "due", label: "截止日期" },
  { value: "project", label: "项目" },
  { value: "priority", label: "优先级" },
  { value: "status", label: "状态" },
];
const SORTS: Array<{ value: SortBy; label: string }> = [
  { value: "due", label: "截止时间" },
  { value: "priority", label: "优先级" },
  { value: "created", label: "最新创建" },
  { value: "manual", label: "手动拖动" },
];
const PRIORITY_NAME = ["", "低", "中", "高"];
const REPEAT_NAME: Record<string, string> = { daily: "每天", weekdays: "工作日", weekly: "每周", monthly: "每月" };

type SheetName = "" | "settings" | "report";
type Toast = { text: string; undo?: () => void };

export function TodoView() {
  const [store, setStore] = useState<TodoStore | null>(null);
  const [phase, setPhase] = useState<Phase>("out");
  const shown = phase === "in";
  const [now, setNow] = useState(() => new Date());
  const [draft, setDraft] = useState("");
  const [expanded, setExpanded] = useState("");
  const [sheet, setSheet] = useState<SheetName>("");
  const [arranging, setArranging] = useState(false);
  const [projectFilter, setProjectFilter] = useState("");
  const [report, setReport] = useState("");
  const [toast, setToast] = useState<Toast | null>(null);
  const [hotkey, setHotkey] = useState("");
  const loaded = useRef(false);
  const closing = useRef(0);
  const sliding = useRef(0);
  const panelRef = useRef<HTMLElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const toastTimer = useRef(0);

  const today = ymd(now);

  // ---- lifecycle ----

  useEffect(() => {
    void todoLoad().then((value) => {
      setStore(value);
      loaded.current = true;
    });
    let stopReload = () => {};
    void onTodosReload(() => {
      void todoLoad().then((value) => setStore(value));
    }).then((unlisten) => (stopReload = unlisten));
    void loadConfig().then((config) => setHotkey(config.todoHotkey));
    let stop = () => {};
    void onConfigChanged((config) => setHotkey(config.todoHotkey)).then((unlisten) => (stop = unlisten));
    const tick = window.setInterval(() => setNow(new Date()), 30_000);
    return () => {
      stop();
      stopReload();
      window.clearInterval(tick);
    };
  }, []);

  const appear = useCallback(() => {
    window.clearTimeout(closing.current);
    closing.current = 0;
    sliding.current += 1;
    const token = sliding.current;
    const live = () => token === sliding.current && !closing.current;
    setNow(new Date());
    // WebKit only paints what is on screen, and a hidden window's page not at
    // all, so a panel sliding in from off-screen was painted strip by strip
    // while it moved: the first frames were dropped and it jumped in. Paint
    // it in place first, nearly invisible, then move it out and slide it in.
    setPhase("paint");
    whenRendering(() => {
      if (!live()) return;
      flushSync(() => setPhase("start"));
      // The window is shown invisible (see todo.rs `open`); with the panel
      // painted off to the right, it can be seen.
      requestAnimationFrame(async () => {
        await todoReveal().catch(() => {});
        if (!live()) return;
        flushSync(() => setPhase("in"));
        window.setTimeout(() => {
          if (!live()) return;
          // A window shadow is computed once from the page as it is now, so
          // it only goes on once the panel sits still, and comes off before
          // it moves again.
          void todoShadow(true);
          input.current?.focus();
        }, SLIDE_IN_MS);
      });
    });
  }, []);

  const slideOut = useCallback(() => {
    if (closing.current) return;
    setArranging(false);
    closing.current = -1;
    void todoShadow(false)
      .catch(() => {})
      .then(() => {
        if (closing.current !== -1) return;
        setPhase("out");
        // Hide only once the slide has finished and that last frame is on
        // screen. Hidden mid-slide, WebKit froze the page there and showed
        // the half-way panel for a few frames on the next open.
        const panel = panelRef.current;
        const finish = () => {
          if (closing.current !== timer) return;
          window.clearTimeout(timer);
          panel?.removeEventListener("transitionend", onEnd);
          requestAnimationFrame(() =>
            requestAnimationFrame(() => {
              if (closing.current !== timer) return;
              closing.current = 0;
              void todoHide();
            }),
          );
        };
        const onEnd = (event: TransitionEvent) => {
          if (event.target === panel && event.propertyName === "transform") finish();
        };
        panel?.addEventListener("transitionend", onEnd);
        // In case no transitionend comes (nothing to animate).
        const timer = window.setTimeout(finish, SLIDE_OUT_MS + 150);
        closing.current = timer;
      });
  }, []);

  useEffect(() => {
    // A window opened before this page mounted missed its open event, so the
    // panel is shown here. A prewarmed, still-hidden window waits for its
    // event instead.
    if (!isTauri()) {
      appear();
      return;
    }
    void getCurrentWindow()
      .isVisible()
      .then((visible) => visible && appear());
    const stops: Array<() => void> = [];
    let cancelled = false;
    void Promise.all([listen("tip:todo-open", appear), listen("tip:todo-close", slideOut)]).then((list) => {
      if (cancelled) list.forEach((stop) => stop());
      else stops.push(...list);
    });
    return () => {
      cancelled = true;
      stops.forEach((stop) => stop());
    };
  }, [appear, slideOut]);

  useEffect(() => {
    if (!loaded.current || !store) return;
    todoSave(store).catch((err) => flash(errorMessage(err)));
  }, [store]);

  const view = store?.prefs.view ?? "today";
  const width = store?.prefs.width ?? 380;
  // Only the width setting sizes the window; switching views never does.
  useEffect(() => {
    if (!loaded.current) return;
    void todoResize(width);
  }, [width, store !== null]);

  // ---- updates ----

  function flash(text: string, undo?: () => void) {
    window.clearTimeout(toastTimer.current);
    setToast({ text, undo });
    toastTimer.current = window.setTimeout(() => setToast(null), undo ? 5000 : 2200);
  }

  const mutate = (fn: (current: TodoStore) => TodoStore) => setStore((current) => (current ? fn(current) : current));
  const patchItem = (id: string, patch: Partial<Todo>) =>
    mutate((current) => ({ ...current, items: current.items.map((item) => (item.id === id ? { ...item, ...patch } : item)) }));
  const setPrefs = (patch: Partial<TodoPrefs>) => mutate((current) => ({ ...current, prefs: { ...current.prefs, ...patch } }));
  const addProject = (name: string) =>
    mutate((current) =>
      current.projects.some((project) => project.name === name)
        ? current
        : {
            ...current,
            projects: [...current.projects, { name, color: PROJECT_COLORS[current.projects.length % PROJECT_COLORS.length] }],
          },
    );

  function add() {
    if (!store) return;
    const text = draft.trim();
    if (!text) return;
    const parsed = parseQuickAdd(text, today, store.prefs.weekStart);
    const stamp = Date.now();
    const item: Todo = {
      ...blankTodo(stamp),
      ...parsed,
      project: parsed.project || projectFilter,
      // Typed into 今天, an undated item is for today; one that waits on someone stays undated.
      due: parsed.due || (view === "today" && parsed.status !== "waiting" ? today : ""),
      waitingSince: parsed.status === "waiting" ? stamp : 0,
      order: Math.min(0, ...store.items.map((entry) => entry.order)) - 1,
    };
    if (item.project) addProject(item.project);
    mutate((current) => ({ ...current, items: [item, ...current.items] }));
    setDraft("");
  }

  function toggleDone(item: Todo) {
    if (item.status === "done") {
      patchItem(item.id, { status: "todo", doneAt: 0 });
      return;
    }
    const { done, next } = complete(item, Date.now(), today);
    mutate((current) => ({
      ...current,
      items: [...current.items.map((entry) => (entry.id === item.id ? done : entry)), ...(next ? [next] : [])],
    }));
    if (next) flash(`已完成，下一次在${dueLabel(next.due, today)}`);
  }

  function toggleWaiting(item: Todo) {
    patchItem(
      item.id,
      item.status === "waiting" ? { status: "todo", waitingSince: 0 } : { status: "waiting", waitingSince: Date.now() },
    );
  }

  function remove(item: Todo) {
    const index = store?.items.findIndex((entry) => entry.id === item.id) ?? -1;
    mutate((current) => ({ ...current, items: current.items.filter((entry) => entry.id !== item.id) }));
    setExpanded("");
    flash("已删除", () =>
      mutate((current) => {
        const items = [...current.items];
        items.splice(Math.max(0, index), 0, item);
        return { ...current, items };
      }),
    );
  }

  function reorder(dragged: string, before: string | null) {
    mutate((current) => {
      const sorted = [...current.items].sort((a, b) => a.order - b.order);
      const moving = sorted.find((item) => item.id === dragged);
      if (!moving) return current;
      const rest = sorted.filter((item) => item.id !== dragged);
      const at = before ? rest.findIndex((item) => item.id === before) : rest.length;
      rest.splice(at < 0 ? rest.length : at, 0, moving);
      const order = new Map(rest.map((item, index) => [item.id, index]));
      return { ...current, items: current.items.map((item) => ({ ...item, order: order.get(item.id) ?? item.order })) };
    });
  }

  // ---- keys ----

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      if (arranging) setArranging(false);
      else if (sheet) setSheet("");
      else if (expanded) setExpanded("");
      else slideOut();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [arranging, sheet, expanded, slideOut]);

  // ---- derived ----

  const items = useMemo(
    () => (store ? store.items.filter((item) => !projectFilter || item.project === projectFilter) : []),
    [store, projectFilter],
  );
  const sections: Section[] = useMemo(() => {
    if (!store) return [];
    return view === "list" ? listSections(items, store.prefs, today) : todaySections(items, today, store.prefs.showDone);
  }, [store, items, view, today]);
  const counts = useMemo(() => stats(store?.items ?? [], today, store?.prefs.weekStart ?? 1), [store, today]);
  const preview = useMemo(() => (draft.trim() && store ? parseQuickAdd(draft, today, store.prefs.weekStart) : null), [draft, today, store]);

  if (!store) return <div className="todo-host" />;
  const { prefs, projects } = store;
  const countdown = offWorkLabel(now, prefs.offWork);
  const date = fromYmd(today);

  return (
    <div className="todo-host" onMouseDown={(event) => event.target === event.currentTarget && slideOut()}>
      <section ref={panelRef} className={`todo-panel is-${phase}`} aria-label="待办">
        <header className="todo-head" data-tauri-drag-region>
          <div className="todo-title" data-tauri-drag-region>
            <h1 data-tauri-drag-region>待办</h1>
            <p data-tauri-drag-region>
              {date.getMonth() + 1}月{date.getDate()}日 {weekdayName(today)}
              {countdown ? <span className={countdown === "已下班" ? "todo-off is-off" : "todo-off"}> · {countdown}</span> : null}
            </p>
          </div>
          <div className="todo-head-actions">
            <button
              type="button"
              className={prefs.pinned ? "todo-icon-btn is-on" : "todo-icon-btn"}
              title={prefs.pinned ? "取消置顶（失焦时自动收起）" : "置顶（一直显示在最前面）"}
              aria-pressed={prefs.pinned}
              onClick={() => setPrefs({ pinned: !prefs.pinned })}
            >
              <PinIcon size={16} filled={prefs.pinned} />
            </button>
            <button type="button" className="todo-icon-btn" title="设置" onClick={() => setSheet(sheet === "settings" ? "" : "settings")}>
              <GearIcon size={16} />
            </button>
            <button type="button" className="todo-icon-btn" title="收起（Esc）" onClick={slideOut}>
              <CloseIcon size={16} />
            </button>
          </div>
        </header>

        <div className="todo-stats">
          <button type="button" className="todo-stat" onClick={() => setPrefs({ view: "today" })}>
            <span>今日</span>
            <b>
              {counts.todayDone}
              <small>/{counts.todayTotal}</small>
            </b>
            <i className="todo-progress" style={{ ["--p" as string]: counts.todayTotal ? counts.todayDone / counts.todayTotal : 0 }} />
          </button>
          <button type="button" className={counts.overdue ? "todo-stat is-danger" : "todo-stat"} onClick={() => setPrefs({ view: "today" })}>
            <span>逾期</span>
            <b>{counts.overdue}</b>
          </button>
          <button
            type="button"
            className={counts.waiting ? "todo-stat is-warn" : "todo-stat"}
            onClick={() => setPrefs({ view: "list", groupBy: "status" })}
          >
            <span>等别人</span>
            <b>{counts.waiting}</b>
          </button>
        </div>

        <div className="todo-tabs">
          <div className="todo-seg is-tabs">
            {VIEWS.map((item) => (
              <button
                key={item.value}
                type="button"
                className={view === item.value ? "is-on" : ""}
                onClick={() => {
                  setPrefs({ view: item.value });
                  setArranging(false);
                }}
              >
                {item.label}
              </button>
            ))}
          </div>
          {view === "list" ? (
            <button
              type="button"
              className={arranging ? "todo-icon-btn is-on" : "todo-icon-btn"}
              title="排列方式"
              onClick={() => setArranging(!arranging)}
            >
              <SlidersIcon size={16} />
            </button>
          ) : null}
        </div>

        {arranging && view === "list" ? (
          <div className="todo-arrange">
            <div className="todo-field">
              <span className="todo-field-label">分组</span>
              <div className="todo-seg is-small">
                {GROUPS.map((item) => (
                  <button key={item.value} type="button" className={prefs.groupBy === item.value ? "is-on" : ""} onClick={() => setPrefs({ groupBy: item.value })}>
                    {item.label}
                  </button>
                ))}
              </div>
            </div>
            <div className="todo-field">
              <span className="todo-field-label">排序</span>
              <div className="todo-seg is-small">
                {SORTS.map((item) => (
                  <button key={item.value} type="button" className={prefs.sortBy === item.value ? "is-on" : ""} onClick={() => setPrefs({ sortBy: item.value })}>
                    {item.label}
                  </button>
                ))}
              </div>
            </div>
          </div>
        ) : null}

        {projects.length && view !== "today" ? (
          <div className="todo-filter">
            <button type="button" className={!projectFilter ? "todo-pill is-on" : "todo-pill"} onClick={() => setProjectFilter("")}>
              全部
            </button>
            {projects.map((project) => (
              <button
                key={project.name}
                type="button"
                className={projectFilter === project.name ? "todo-pill is-on" : "todo-pill"}
                onClick={() => setProjectFilter(projectFilter === project.name ? "" : project.name)}
              >
                <i className="todo-dot" style={{ background: HUES[project.color] ?? HUES.gray }} />
                {project.name}
              </button>
            ))}
          </div>
        ) : null}

        <form
          className="todo-add"
          onSubmit={(event) => {
            event.preventDefault();
            add();
          }}
        >
          <PlusIcon size={16} />
          <input
            ref={input}
            value={draft}
            placeholder="周五前 交方案 #客户A !高 @老王"
            onChange={(event) => setDraft(event.target.value)}
          />
          {draft.trim() ? <kbd>↵</kbd> : null}
        </form>
        {preview ? (
          <div className="todo-parse" aria-live="polite">
            <span className="todo-parse-title">{preview.title}</span>
            {preview.due || (view === "today" && preview.status !== "waiting") ? (
              <span>
                {preview.start ? `${dueLabel(preview.start, today)} → ` : ""}
                {dueLabel(preview.due || today, today)}
                {preview.dueTime ? ` ${preview.dueTime}` : ""}
              </span>
            ) : null}
            {preview.project || projectFilter ? <ProjectChip projects={projects} name={preview.project || projectFilter} /> : null}
            {preview.priority ? <span className={`todo-prio is-p${preview.priority}`}>{PRIORITY_NAME[preview.priority]}</span> : null}
            {preview.person ? <span>@{preview.person}</span> : null}
            {preview.status === "waiting" ? <span className="todo-warn">等别人</span> : null}
            {preview.repeat !== "none" ? <span>{REPEAT_NAME[preview.repeat]}</span> : null}
          </div>
        ) : null}

        <div className="todo-body">
          {view === "gantt" ? (
            <Gantt
              items={items}
              projects={projects}
              prefs={prefs}
              today={today}
              onPatch={patchItem}
              onPrefs={setPrefs}
              onOpen={(id) => {
                setPrefs({ view: "list" });
                setExpanded(id);
              }}
            />
          ) : sections.length === 0 ? (
            <Empty view={view} />
          ) : (
            sections.map((section) => (
              <div key={section.key} className="todo-section">
                <div className={section.tone ? `todo-section-title is-${section.tone}` : "todo-section-title"}>
                  {section.label}
                  <em>{section.items.length}</em>
                </div>
                {section.items.map((item) => (
                  <Row
                    key={item.id}
                    item={item}
                    store={store}
                    today={today}
                    now={now}
                    open={expanded === item.id}
                    draggable={view === "list" && prefs.sortBy === "manual" && section.key !== "done"}
                    onToggle={() => setExpanded(expanded === item.id ? "" : item.id)}
                    onDone={() => toggleDone(item)}
                    onWaiting={() => toggleWaiting(item)}
                    onPatch={(patch) => patchItem(item.id, patch)}
                    onDelete={() => remove(item)}
                    onAddProject={addProject}
                    onReorder={reorder}
                  />
                ))}
              </div>
            ))
          )}
        </div>

        <footer className="todo-foot">
          <span>
            本周完成 <b>{counts.weekDone}</b> 项
          </span>
          <button
            type="button"
            className="todo-text-btn is-accent"
            onClick={() => {
              setReport(weeklyReport(store.items, today, prefs.weekStart));
              setSheet("report");
            }}
          >
            <ReportIcon size={14} /> 生成周报
          </button>
        </footer>

        {sheet === "settings" ? (
          <Sheet title="设置" onClose={() => setSheet("")}>
            <Settings
              store={store}
              hotkey={hotkey}
              onPrefs={setPrefs}
              onProjects={(projects) => mutate((current) => ({ ...current, projects }))}
              onClearDone={() => {
                const before = store.items;
                mutate((current) => ({ ...current, items: current.items.filter((item) => item.status !== "done") }));
                flash("已清除已完成", () => mutate((current) => ({ ...current, items: before })));
              }}
            />
          </Sheet>
        ) : null}
        {sheet === "report" ? (
          <Sheet title="本周周报" onClose={() => setSheet("")}>
            <textarea className="todo-report" value={report} onChange={(event) => setReport(event.target.value)} spellCheck={false} />
            <div className="todo-sheet-foot">
              <span className="todo-faint">按项目整理，可以先改再复制</span>
              <button
                type="button"
                className="todo-primary"
                onClick={() =>
                  copyText(report)
                    .then(() => flash("周报已复制"))
                    .catch((err) => flash(errorMessage(err)))
                }
              >
                <CopyIcon size={14} /> 复制
              </button>
            </div>
          </Sheet>
        ) : null}

        {toast ? (
          <div className="todo-toast" role="status">
            {toast.text}
            {toast.undo ? (
              <button
                type="button"
                onClick={() => {
                  toast.undo?.();
                  setToast(null);
                }}
              >
                撤销
              </button>
            ) : null}
          </div>
        ) : null}
      </section>
      {!isTauri() && !shown ? (
        <button type="button" className="todo-reopen" onClick={appear}>
          打开待办
        </button>
      ) : null}
    </div>
  );
}

function Empty({ view }: { view: ViewName }) {
  return (
    <div className="todo-empty">
      <CheckIcon size={28} />
      <b>{view === "today" ? "今天没有待办" : "清单是空的"}</b>
      <p>在上面一句话记下来：日期、#项目、!优先级、@对接人都能直接写。</p>
    </div>
  );
}

function Row({
  item,
  store,
  today,
  now,
  open,
  draggable,
  onToggle,
  onDone,
  onWaiting,
  onPatch,
  onDelete,
  onAddProject,
  onReorder,
}: {
  item: Todo;
  store: TodoStore;
  today: string;
  now: Date;
  open: boolean;
  draggable: boolean;
  onToggle: () => void;
  onDone: () => void;
  onWaiting: () => void;
  onPatch: (patch: Partial<Todo>) => void;
  onDelete: () => void;
  onAddProject: (name: string) => void;
  onReorder: (dragged: string, before: string | null) => void;
}) {
  const done = item.status === "done";
  const late = !done && !!item.due && item.due < today;
  const waitedDays = item.status === "waiting" && item.waitingSince ? Math.floor((now.getTime() - item.waitingSince) / 86_400_000) : -1;
  const ring = item.priority ? ["", "#378add", "#ba7517", "#e24b4a"][item.priority] : undefined;

  // Pointer-driven reordering: HTML5 drag events do not reach the page on
  // Windows while Tauri handles file drops.
  const grab = (event: React.PointerEvent) => {
    event.preventDefault();
    const row = (event.currentTarget as HTMLElement).closest(".todo-row") as HTMLElement | null;
    const list = row?.closest(".todo-body");
    if (!row || !list) return;
    row.classList.add("is-dragging");
    let before: string | null = null;
    let marker: HTMLElement | null = null;
    const onMove = (move: PointerEvent) => {
      const rows = [...list.querySelectorAll<HTMLElement>(".todo-row[data-draggable='true']")].filter((el) => el !== row);
      marker?.classList.remove("is-drop-before");
      const target = rows.find((el) => {
        const rect = el.getBoundingClientRect();
        return move.clientY < rect.top + rect.height / 2;
      });
      before = target?.dataset.id ?? null;
      marker = target ?? null;
      marker?.classList.add("is-drop-before");
      row.style.transform = `translateY(${move.clientY - event.clientY}px)`;
    };
    const onUp = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      row.classList.remove("is-dragging");
      row.style.transform = "";
      marker?.classList.remove("is-drop-before");
      onReorder(item.id, before);
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
  };

  return (
    <div className={["todo-row", done ? "is-done" : "", open ? "is-open" : ""].join(" ")} data-id={item.id} data-draggable={draggable}>
      <div className="todo-row-main">
        <button
          type="button"
          className="todo-check"
          style={ring ? { borderColor: ring, background: done ? undefined : `color-mix(in srgb, ${ring} 10%, transparent)` } : undefined}
          aria-label={done ? "标记为未完成" : "完成"}
          onClick={onDone}
        >
          {done ? <CheckIcon size={12} /> : null}
        </button>
        <div className="todo-row-text" onClick={onToggle}>
          <span className="todo-row-title">{item.title || "（无标题）"}</span>
          <span className="todo-meta">
            {item.due ? (
              <span className={late ? "is-danger" : item.due === today ? "is-today" : ""}>
                {item.start && item.start !== item.due ? `${dueLabel(item.start, today)} → ` : ""}
                {dueLabel(item.due, today)}
                {item.dueTime ? ` ${item.dueTime}` : ""}
              </span>
            ) : null}
            <ProjectChip projects={store.projects} name={item.project} />
            {item.status === "waiting" ? (
              <span className="todo-warn">
                <HourglassIcon size={11} /> 等{item.person || "对方"}
                {waitedDays > 0 ? ` · ${waitedDays} 天` : ""}
              </span>
            ) : item.person ? (
              <span>@{item.person}</span>
            ) : null}
            {item.repeat !== "none" ? (
              <span title={REPEAT_NAME[item.repeat]}>
                <RepeatIcon size={11} />
              </span>
            ) : null}
            {item.notes ? <span className="todo-faint">备注</span> : null}
          </span>
        </div>
        {!done ? (
          <button
            type="button"
            className={item.status === "waiting" ? "todo-row-btn is-on" : "todo-row-btn"}
            title={item.status === "waiting" ? "不再等待" : "在等别人"}
            onClick={onWaiting}
          >
            <HourglassIcon size={14} />
          </button>
        ) : null}
        {draggable ? (
          <span className="todo-row-btn todo-grip" onPointerDown={grab} title="拖动排序">
            <GripIcon size={14} />
          </span>
        ) : null}
      </div>
      {open ? (
        <Editor
          item={item}
          projects={store.projects}
          today={today}
          weekStart={store.prefs.weekStart}
          onPatch={onPatch}
          onDelete={onDelete}
          onAddProject={onAddProject}
        />
      ) : null}
    </div>
  );
}

function Settings({
  store,
  hotkey,
  onPrefs,
  onProjects,
  onClearDone,
}: {
  store: TodoStore;
  hotkey: string;
  onPrefs: (patch: Partial<TodoPrefs>) => void;
  onProjects: (projects: TodoStore["projects"]) => void;
  onClearDone: () => void;
}) {
  const { prefs, projects } = store;
  const [offWork, setOffWork] = useState(prefs.offWork);
  const doneCount = store.items.filter((item) => item.status === "done").length;
  return (
    <div className="todo-settings">
      <div className="todo-setting">
        <span>面板宽度</span>
        <div className="todo-seg is-small">
          {WIDTHS.map((item) => (
            <button key={item.value} type="button" className={prefs.width === item.value ? "is-on" : ""} onClick={() => onPrefs({ width: item.value })}>
              {item.label}
            </button>
          ))}
        </div>
      </div>
      <div className="todo-setting">
        <span>每周从</span>
        <div className="todo-seg is-small">
          {[
            { value: 1, label: "周一" },
            { value: 0, label: "周日" },
          ].map((item) => (
            <button key={item.value} type="button" className={prefs.weekStart === item.value ? "is-on" : ""} onClick={() => onPrefs({ weekStart: item.value })}>
              {item.label}
            </button>
          ))}
        </div>
      </div>
      <div className="todo-setting">
        <span>
          下班时间
          <small>标题下显示倒计时</small>
        </span>
        <input
          className="todo-time"
          value={offWork}
          maxLength={5}
          onChange={(event) => setOffWork(event.target.value.replace("：", ":"))}
          onBlur={() => {
            const match = /^(\d{1,2}):?(\d{2})$/.exec(offWork.trim());
            if (!match || Number(match[1]) > 23 || Number(match[2]) > 59) {
              setOffWork(prefs.offWork);
              return;
            }
            const value = `${match[1].padStart(2, "0")}:${match[2]}`;
            setOffWork(value);
            onPrefs({ offWork: value });
          }}
        />
      </div>
      <div className="todo-setting">
        <span>显示已完成</span>
        <button
          type="button"
          role="switch"
          aria-checked={prefs.showDone}
          className={prefs.showDone ? "todo-switch is-on" : "todo-switch"}
          onClick={() => onPrefs({ showDone: !prefs.showDone })}
        >
          <i />
        </button>
      </div>
      <div className="todo-setting">
        <span>
          唤出快捷键
          <small>{hotkey ? <Keys combo={hotkey} /> : "未设置"}</small>
        </span>
        <button type="button" className="todo-text-btn is-accent" onClick={() => void showWindow("settings")}>
          去设置
        </button>
      </div>

      <div className="todo-setting-group">项目</div>
      {projects.length === 0 ? <p className="todo-faint">输入时写 #项目名 会自动建项目</p> : null}
      {projects.map((project, index) => (
        <div key={project.name} className="todo-setting">
          <span className="todo-project-name">
            <button
              type="button"
              className="todo-dot is-big"
              title="换颜色"
              style={{ background: HUES[project.color] ?? HUES.gray }}
              onClick={() => {
                const next = PROJECT_COLORS[(PROJECT_COLORS.indexOf(project.color as (typeof PROJECT_COLORS)[number]) + 1) % PROJECT_COLORS.length];
                onProjects(projects.map((entry, at) => (at === index ? { ...entry, color: next } : entry)));
              }}
            />
            {project.name}
            <small>{store.items.filter((item) => item.project === project.name && item.status !== "done").length} 项未完成</small>
          </span>
          <button
            type="button"
            className="todo-icon-btn"
            title="删除项目（待办保留）"
            onClick={() => onProjects(projects.filter((_, at) => at !== index))}
          >
            <CloseIcon size={14} />
          </button>
        </div>
      ))}

      <div className="todo-setting-group">数据</div>
      <div className="todo-setting">
        <span>
          清除已完成
          <small>{doneCount} 项</small>
        </span>
        <button type="button" className="todo-text-btn is-danger" disabled={!doneCount} onClick={onClearDone}>
          清除
        </button>
      </div>

      <div className="todo-setting-group">快速录入</div>
      <ul className="todo-help">
        <li>
          <code>周五前</code> <code>明天下午3点</code> <code>11月3日</code> <code>3天后</code> 截止时间
        </li>
        <li>
          <code>周一到周三</code> 时间段，甘特图里显示成一条
        </li>
        <li>
          <code>#客户A</code> 项目 · <code>!高</code> <code>!!</code> 优先级 · <code>@老王</code> 对接人
        </li>
        <li>
          <code>每周五</code> <code>工作日</code> 重复 · 以「等」开头记为等别人
        </li>
      </ul>
    </div>
  );
}

