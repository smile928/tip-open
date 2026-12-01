/**
 * 待办 model: types, the quick-add parser, grouping, repeats, and the weekly
 * report. Pure functions only; the panel and `api.ts` do the I/O.
 * Keep the types in sync with `src-tauri/src/todo.rs`.
 */

export type TodoStatus = "todo" | "waiting" | "done";
export type TodoRepeat = "none" | "daily" | "weekdays" | "weekly" | "monthly";

export type Todo = {
  id: string;
  title: string;
  notes: string;
  project: string;
  /** 0 none, 1 low, 2 medium, 3 high. */
  priority: number;
  status: TodoStatus;
  /** Who the item is with, from `@name`. */
  person: string;
  /** `YYYY-MM-DD` or empty. */
  start: string;
  due: string;
  /** `HH:MM` or empty. */
  dueTime: string;
  repeat: TodoRepeat;
  createdAt: number;
  doneAt: number;
  waitingSince: number;
  order: number;
};

export type Project = { name: string; color: string };

export type TodoView = "today" | "list" | "gantt";
export type GroupBy = "due" | "project" | "priority" | "status";
export type SortBy = "due" | "priority" | "created" | "manual";

export type TodoPrefs = {
  pinned: boolean;
  width: number;
  view: TodoView;
  groupBy: GroupBy;
  sortBy: SortBy;
  /** 1 Monday, 0 Sunday. */
  weekStart: number;
  offWork: string;
  showDone: boolean;
  ganttDays: number;
};

export type TodoStore = { items: Todo[]; projects: Project[]; prefs: TodoPrefs };

export const PROJECT_COLORS = ["purple", "teal", "coral", "blue", "amber", "pink", "green", "gray"] as const;

export const defaultPrefs: TodoPrefs = {
  pinned: false,
  width: 380,
  view: "today",
  groupBy: "due",
  sortBy: "due",
  weekStart: 1,
  offWork: "18:00",
  showDone: true,
  ganttDays: 7,
};

export function emptyStore(): TodoStore {
  return { items: [], projects: [], prefs: { ...defaultPrefs } };
}

export function blankTodo(now: number): Todo {
  return {
    id: newId(now),
    title: "",
    notes: "",
    project: "",
    priority: 0,
    status: "todo",
    person: "",
    start: "",
    due: "",
    dueTime: "",
    repeat: "none",
    createdAt: now,
    doneAt: 0,
    waitingSince: 0,
    order: now,
  };
}

let seq = 0;
export function newId(now: number): string {
  seq = (seq + 1) & 0xff;
  return `${now.toString(16)}${seq.toString(16).padStart(2, "0")}`;
}

// ---- dates (local time, `YYYY-MM-DD`) ----

export function ymd(date: Date): string {
  const m = String(date.getMonth() + 1).padStart(2, "0");
  const d = String(date.getDate()).padStart(2, "0");
  return `${date.getFullYear()}-${m}-${d}`;
}

export function fromYmd(value: string): Date {
  const [y, m, d] = value.split("-").map(Number);
  return new Date(y, m - 1, d);
}

export function addDays(value: string, days: number): string {
  const date = fromYmd(value);
  date.setDate(date.getDate() + days);
  return ymd(date);
}

/** Whole days from `a` to `b`. */
export function diffDays(a: string, b: string): number {
  return Math.round((fromYmd(b).getTime() - fromYmd(a).getTime()) / 86_400_000);
}

export function weekStartOf(value: string, weekStart: number): string {
  const day = fromYmd(value).getDay();
  return addDays(value, -((day - weekStart + 7) % 7));
}

const WEEKDAY_NAMES = ["日", "一", "二", "三", "四", "五", "六"];

export function weekdayName(value: string): string {
  return `周${WEEKDAY_NAMES[fromYmd(value).getDay()]}`;
}

/** 今天, 明天, 周五, or 11月3日 relative to `today`. */
export function dueLabel(due: string, today: string): string {
  const gap = diffDays(today, due);
  if (gap === 0) return "今天";
  if (gap === 1) return "明天";
  if (gap === 2) return "后天";
  if (gap === -1) return "昨天";
  if (gap < 0) return `逾期 ${-gap} 天`;
  if (gap < 7) return weekdayName(due);
  const date = fromYmd(due);
  return `${date.getMonth() + 1}月${date.getDate()}日`;
}

// ---- quick add ----

export type QuickAdd = {
  title: string;
  project: string;
  priority: number;
  person: string;
  status: TodoStatus;
  start: string;
  due: string;
  dueTime: string;
  repeat: TodoRepeat;
};

const CN_DAY: Record<string, number> = { 日: 0, 天: 0, 七: 0, "7": 0, 一: 1, "1": 1, 二: 2, "2": 2, 三: 3, "3": 3, 四: 4, "4": 4, 五: 5, "5": 5, 六: 6, "6": 6 };
const CN_NUM: Record<string, number> = { 一: 1, 两: 2, 二: 2, 三: 3, 四: 4, 五: 5, 六: 6, 七: 7, 八: 8, 九: 9, 十: 10 };

const WEEKDAY = "(下下|下个?|本|这个?|这)?(?:周|星期|礼拜)([一二三四五六日天1-7])";
const DATE_TOKEN = [
  "大后天",
  "后天",
  "明天",
  "明日",
  "今天",
  "今日",
  "今晚",
  "月底",
  "周末",
  WEEKDAY,
  "(\\d{1,2})月(\\d{1,2})[日号]?",
  "(\\d{1,2})[/.](\\d{1,2})(?![\\d点:：])",
  "(\\d{1,2})[号日]",
  "(\\d{1,2}|[一两二三四五六七八九十])天(?:后|以后|之后)",
  "下周",
].join("|");

/** Resolve one date phrase to `YYYY-MM-DD`, or "" when it is not a date. */
export function resolveDate(phrase: string, today: string, weekStart = 1): string {
  const day = fromYmd(today).getDay();
  switch (phrase) {
    case "今天":
    case "今日":
    case "今晚":
      return today;
    case "明天":
    case "明日":
      return addDays(today, 1);
    case "后天":
      return addDays(today, 2);
    case "大后天":
      return addDays(today, 3);
    case "周末":
      return addDays(today, (6 - day + 7) % 7);
    case "下周":
      return addDays(weekStartOf(today, weekStart), 7);
    case "月底": {
      const date = fromYmd(today);
      return ymd(new Date(date.getFullYear(), date.getMonth() + 1, 0));
    }
  }
  let match = new RegExp(`^${WEEKDAY}$`).exec(phrase);
  if (match) {
    const target = CN_DAY[match[2]];
    const prefix = match[1] ?? "";
    // Days in calendar order from the week start: 周日 sits last in a Monday week.
    const pos = (value: number) => (value - weekStart + 7) % 7;
    const base = weekStartOf(today, weekStart);
    if (prefix.startsWith("下下")) return addDays(base, 14 + pos(target));
    if (prefix.startsWith("下")) return addDays(base, 7 + pos(target));
    if (prefix) return addDays(base, pos(target));
    // A bare 周五 means the next one: this week's, or next week's once it passed.
    return addDays(today, (target - day + 7) % 7);
  }
  const date = fromYmd(today);
  match = /^(\d{1,2})月(\d{1,2})[日号]?$/.exec(phrase) ?? /^(\d{1,2})[/.](\d{1,2})$/.exec(phrase);
  if (match) {
    const month = Number(match[1]);
    const dom = Number(match[2]);
    if (month < 1 || month > 12 || dom < 1 || dom > 31) return "";
    let candidate = new Date(date.getFullYear(), month - 1, dom);
    if (ymd(candidate) < today) candidate = new Date(date.getFullYear() + 1, month - 1, dom);
    return ymd(candidate);
  }
  match = /^(\d{1,2})[号日]$/.exec(phrase);
  if (match) {
    const dom = Number(match[1]);
    if (dom < 1 || dom > 31) return "";
    let candidate = new Date(date.getFullYear(), date.getMonth(), dom);
    if (ymd(candidate) < today) candidate = new Date(date.getFullYear(), date.getMonth() + 1, dom);
    return ymd(candidate);
  }
  match = /^(\d{1,2}|[一两二三四五六七八九十])天(?:后|以后|之后)$/.exec(phrase);
  if (match) {
    const count = CN_NUM[match[1]] ?? Number(match[1]);
    return addDays(today, count);
  }
  return "";
}

/**
 * Split a one-line entry such as `周五前 交方案 #客户A !高 @老王` into fields.
 * Recognized phrases are removed from the title.
 */
export function parseQuickAdd(input: string, today: string, weekStart = 1): QuickAdd {
  let text = ` ${input.trim()} `;
  const out: QuickAdd = {
    title: "",
    project: "",
    priority: 0,
    person: "",
    status: "todo",
    start: "",
    due: "",
    dueTime: "",
    repeat: "none",
  };
  const take = (pattern: RegExp, handle: (match: RegExpExecArray) => void) => {
    const match = pattern.exec(text);
    if (!match) return;
    handle(match);
    text = `${text.slice(0, match.index)} ${text.slice(match.index + match[0].length)}`;
  };

  take(/[#＃]([^\s#＃@＠!！]+)/, (m) => (out.project = m[1]));
  take(/[@＠]([^\s#＃@＠!！]+)/, (m) => (out.person = m[1]));
  // !高 / !3 / !!!, !中 / !2 / !!, !低 / !1 / !
  take(/[!！](高|中|低|[1-3]|[!！]{0,2})(?=\s|$)/, (m) => {
    const named: Record<string, number> = { 高: 3, "3": 3, 中: 2, "2": 2, 低: 1, "1": 1 };
    out.priority = named[m[1]] ?? m[1].length + 1;
  });

  take(/每天|每日/, () => (out.repeat = "daily"));
  take(/每个?工作日|工作日/, () => (out.repeat = "weekdays"));
  take(/每月(\d{1,2})[号日]?/, (m) => {
    out.repeat = "monthly";
    out.due = resolveDate(`${m[1]}号`, today, weekStart);
  });
  take(/每月/, () => (out.repeat = "monthly"));
  take(/每(?:周|星期|礼拜)([一二三四五六日天1-7])?/, (m) => {
    out.repeat = "weekly";
    if (m[1]) out.due = resolveDate(`周${m[1]}`, today, weekStart);
  });

  const range = new RegExp(`(${DATE_TOKEN})\\s*(?:到|至|~|～|—|-)\\s*(${DATE_TOKEN})`);
  take(range, (m) => {
    const parts = m[0].split(/\s*(?:到|至|~|～|—|-)\s*/);
    const start = resolveDate(parts[0], today, weekStart);
    // The end counts from the start: 周一到周三 on a Wednesday is next Mon–Wed.
    const due = start ? resolveDate(parts[parts.length - 1], start, weekStart) : "";
    if (start && due) {
      out.start = start <= due ? start : due;
      out.due = start <= due ? due : start;
    }
  });
  if (!out.due) {
    take(new RegExp(`(${DATE_TOKEN})(?:之前|以前|前|截止)?`), (m) => {
      const phrase = m[0].replace(/(?:之前|以前|前|截止)$/, "");
      out.due = resolveDate(phrase, today, weekStart);
      if (phrase === "今晚" && !out.dueTime) out.dueTime = "20:00";
    });
  }

  take(
    /(上午|早上|早|中午|下午|晚上|今晚|晚)?\s*(\d{1,2})(?:[:：](\d{2})|点(?:(半)|(\d{1,2})分?)?)(?:之前|以前|前)?/,
    (m) => {
      let hour = Number(m[2]);
      const minute = m[3] ? Number(m[3]) : m[4] ? 30 : m[5] ? Number(m[5]) : 0;
      const period = m[1] ?? "";
      if (/下午|晚/.test(period) && hour < 12) hour += 12;
      if (period === "中午" && hour < 6) hour += 12;
      if (hour > 23 || minute > 59) return;
      out.dueTime = `${String(hour).padStart(2, "0")}:${String(minute).padStart(2, "0")}`;
      if (period === "今晚") out.due = out.due || today;
    },
  );
  if (out.dueTime && !out.due) out.due = today;

  out.title = text.replace(/\s+/g, " ").trim();
  if (/^等/.test(out.title)) out.status = "waiting";
  if (!out.title) out.title = input.trim();
  return out;
}

// ---- repeats ----

/** The next due date after `due` for a repeating item. */
export function nextDue(repeat: TodoRepeat, due: string): string {
  switch (repeat) {
    case "daily":
      return addDays(due, 1);
    case "weekdays": {
      let next = addDays(due, 1);
      while ([0, 6].includes(fromYmd(next).getDay())) next = addDays(next, 1);
      return next;
    }
    case "weekly":
      return addDays(due, 7);
    case "monthly": {
      const date = fromYmd(due);
      const target = new Date(date.getFullYear(), date.getMonth() + 1, 1);
      const last = new Date(target.getFullYear(), target.getMonth() + 1, 0).getDate();
      target.setDate(Math.min(date.getDate(), last));
      return ymd(target);
    }
    default:
      return "";
  }
}

/**
 * Mark an item done. A repeating item stays as the done record and a fresh
 * copy is returned for the next date (never earlier than today).
 */
export function complete(item: Todo, now: number, today: string): { done: Todo; next: Todo | null } {
  const done: Todo = { ...item, status: "done", doneAt: now, repeat: "none" };
  if (item.repeat === "none") return { done, next: null };
  let due = item.due || today;
  do due = nextDue(item.repeat, due);
  while (due <= today);
  const span = item.start && item.due ? diffDays(item.start, item.due) : 0;
  const next: Todo = {
    ...item,
    id: newId(now),
    status: "todo",
    doneAt: 0,
    waitingSince: 0,
    createdAt: now,
    due,
    start: item.start ? addDays(due, -span) : "",
  };
  return { done, next };
}

// ---- views ----

export function isOverdue(item: Todo, today: string): boolean {
  return item.status !== "done" && !!item.due && item.due < today;
}

export type Section = { key: string; label: string; tone?: "danger" | "warning" | "muted"; items: Todo[] };

function byDue(a: Todo, b: Todo): number {
  const ad = a.due ? `${a.due} ${a.dueTime || "99:99"}` : "9999";
  const bd = b.due ? `${b.due} ${b.dueTime || "99:99"}` : "9999";
  return ad.localeCompare(bd) || b.priority - a.priority || a.order - b.order;
}

export function sortItems(items: Todo[], sortBy: SortBy): Todo[] {
  const list = [...items];
  if (sortBy === "manual") list.sort((a, b) => a.order - b.order);
  else if (sortBy === "priority") list.sort((a, b) => b.priority - a.priority || byDue(a, b));
  else if (sortBy === "created") list.sort((a, b) => b.createdAt - a.createdAt);
  else list.sort(byDue);
  return list;
}

/** 今天 view: overdue, today (due today or a range spanning today), waiting, done today. */
export function todaySections(items: Todo[], today: string, showDone: boolean): Section[] {
  const open = items.filter((item) => item.status !== "done");
  const overdue = open.filter((item) => isOverdue(item, today));
  const waiting = open.filter((item) => item.status === "waiting" && !isOverdue(item, today));
  const now = open.filter(
    (item) =>
      item.status === "todo" &&
      !isOverdue(item, today) &&
      (item.due === today || (!!item.start && item.start <= today && !!item.due && item.due >= today)),
  );
  const soon = open.filter(
    (item) => item.status === "todo" && !!item.due && item.due > today && diffDays(today, item.due) <= 3 && !(item.start && item.start <= today),
  );
  const doneToday = items.filter((item) => item.status === "done" && item.doneAt && ymd(new Date(item.doneAt)) === today);
  const sections: Section[] = [
    { key: "overdue", label: "逾期", tone: "danger", items: sortItems(overdue, "due") },
    { key: "today", label: "今天", items: sortItems(now, "due") },
    { key: "waiting", label: "等别人", tone: "warning", items: sortItems(waiting, "due") },
    { key: "soon", label: "接下来 3 天", items: sortItems(soon, "due") },
  ];
  if (showDone) sections.push({ key: "done", label: "今天已完成", tone: "muted", items: doneToday.sort((a, b) => b.doneAt - a.doneAt) });
  return sections.filter((section) => section.items.length > 0);
}

const PRIORITY_LABEL = ["无优先级", "低", "中", "高"];

/** 清单 view: everything, grouped and sorted by the panel's choice. */
export function listSections(items: Todo[], prefs: TodoPrefs, today: string): Section[] {
  const open = items.filter((item) => item.status !== "done");
  const done = items.filter((item) => item.status === "done").sort((a, b) => b.doneAt - a.doneAt);
  const groups = new Map<string, Section>();
  const put = (key: string, label: string, item: Todo, tone?: Section["tone"]) => {
    if (!groups.has(key)) groups.set(key, { key, label, tone, items: [] });
    groups.get(key)!.items.push(item);
  };
  for (const item of open) {
    if (prefs.groupBy === "project") put(`p:${item.project}`, item.project || "未归类", item);
    else if (prefs.groupBy === "priority") put(`r:${3 - item.priority}`, PRIORITY_LABEL[item.priority], item, item.priority === 3 ? "danger" : undefined);
    else if (prefs.groupBy === "status") {
      if (item.status === "waiting") put("s:1", "等别人", item, "warning");
      else put("s:0", "进行中", item);
    } else {
      const weekEnd = addDays(weekStartOf(today, prefs.weekStart), 6);
      if (!item.due) put("d:5", "无日期", item);
      else if (item.due < today) put("d:0", "逾期", item, "danger");
      else if (item.due === today) put("d:1", "今天", item);
      else if (item.due === addDays(today, 1)) put("d:2", "明天", item);
      else if (item.due <= weekEnd) put("d:3", "本周", item);
      else put("d:4", "以后", item);
    }
  }
  const keys = [...groups.keys()].sort((a, b) => {
    if (a === "p:") return 1;
    if (b === "p:") return -1;
    return a.localeCompare(b, "zh-CN");
  });
  const sections = keys.map((key) => {
    const section = groups.get(key)!;
    return { ...section, items: sortItems(section.items, prefs.sortBy) };
  });
  if (prefs.showDone && done.length) sections.push({ key: "done", label: "已完成", tone: "muted", items: done.slice(0, 50) });
  return sections;
}

export type Stats = { todayDone: number; todayTotal: number; overdue: number; waiting: number; weekDone: number };

export function stats(items: Todo[], today: string, weekStart: number): Stats {
  const week = weekStartOf(today, weekStart);
  let todayDone = 0;
  let todayTotal = 0;
  let overdue = 0;
  let waiting = 0;
  let weekDone = 0;
  for (const item of items) {
    const doneDay = item.doneAt ? ymd(new Date(item.doneAt)) : "";
    if (item.status === "done") {
      if (doneDay === today) {
        todayDone += 1;
        todayTotal += 1;
      }
      if (doneDay >= week && doneDay <= today) weekDone += 1;
      continue;
    }
    if (isOverdue(item, today)) overdue += 1;
    if (item.status === "waiting") waiting += 1;
    if (item.due === today) todayTotal += 1;
  }
  return { todayDone, todayTotal, overdue, waiting, weekDone };
}

/** 距下班 1小时55分, 已下班, or "" on weekends. */
export function offWorkLabel(now: Date, offWork: string): string {
  if (now.getDay() === 0 || now.getDay() === 6) return "";
  const [h, m] = offWork.split(":").map(Number);
  const end = new Date(now);
  end.setHours(h, m, 0, 0);
  const minutes = Math.floor((end.getTime() - now.getTime()) / 60_000);
  if (minutes <= 0) return "已下班";
  const hours = Math.floor(minutes / 60);
  return hours ? `距下班 ${hours}小时${minutes % 60}分` : `距下班 ${minutes}分钟`;
}

/** 本周周报: done this week by project, what is still open, and next week. */
export function weeklyReport(items: Todo[], today: string, weekStart: number): string {
  const start = weekStartOf(today, weekStart);
  const end = addDays(start, 6);
  const nextEnd = addDays(end, 7);
  const label = (value: string) => {
    const date = fromYmd(value);
    return `${date.getMonth() + 1}月${date.getDate()}日`;
  };
  const byProject = (list: Todo[]) => {
    const map = new Map<string, Todo[]>();
    for (const item of list) {
      const key = item.project || "其他";
      map.set(key, [...(map.get(key) ?? []), item]);
    }
    return [...map.entries()];
  };
  const lines = [`本周工作（${label(start)} - ${label(end)}）`, ""];
  const done = items.filter((item) => {
    if (item.status !== "done" || !item.doneAt) return false;
    const day = ymd(new Date(item.doneAt));
    return day >= start && day <= end;
  });
  lines.push("一、已完成");
  if (!done.length) lines.push("（无）");
  for (const [project, list] of byProject(done)) {
    lines.push(`【${project}】`);
    list.forEach((item, index) => lines.push(`${index + 1}. ${item.title}`));
  }
  const open = items.filter((item) => item.status !== "done" && (!item.due || item.due <= end || (item.start && item.start <= end)));
  lines.push("", "二、进行中");
  if (!open.length) lines.push("（无）");
  for (const [project, list] of byProject(open)) {
    lines.push(`【${project}】`);
    list.forEach((item, index) => {
      const notes = [item.due ? `截止 ${label(item.due)}` : "", item.status === "waiting" ? `等待${item.person ? ` ${item.person}` : "中"}` : ""].filter(Boolean);
      lines.push(`${index + 1}. ${item.title}${notes.length ? `（${notes.join("，")}）` : ""}`);
    });
  }
  const next = items.filter((item) => item.status !== "done" && item.due > end && item.due <= nextEnd);
  lines.push("", "三、下周计划");
  if (!next.length) lines.push("（无）");
  next.sort(byDue).forEach((item, index) => lines.push(`${index + 1}. ${item.title}（${label(item.due)}）`));
  return lines.join("\n");
}
