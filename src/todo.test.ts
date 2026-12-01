import assert from "node:assert/strict";
import test from "node:test";
import {
  blankTodo,
  complete,
  dueLabel,
  emptyStore,
  listSections,
  nextDue,
  offWorkLabel,
  parseQuickAdd,
  resolveDate,
  stats,
  todaySections,
  weeklyReport,
  type Todo,
} from "./todo.ts";

// 2026-10-28 is a Wednesday.
const TODAY = "2026-10-28";

test("quick add splits project, priority, person, and a deadline", () => {
  const parsed = parseQuickAdd("周五前 交方案 #客户A !高 @老王", TODAY);
  assert.equal(parsed.title, "交方案");
  assert.equal(parsed.project, "客户A");
  assert.equal(parsed.priority, 3);
  assert.equal(parsed.person, "老王");
  assert.equal(parsed.due, "2026-10-30");
  assert.equal(parsed.status, "todo");
});

test("quick add reads times and sets today when only a time is given", () => {
  assert.deepEqual(
    [parseQuickAdd("下午3点 评审接口文档", TODAY).dueTime, parseQuickAdd("下午3点 评审接口文档", TODAY).due],
    ["15:00", TODAY],
  );
  assert.equal(parseQuickAdd("明天 9:30 晨会", TODAY).dueTime, "09:30");
  assert.equal(parseQuickAdd("明天 9:30 晨会", TODAY).due, "2026-10-29");
  assert.equal(parseQuickAdd("晚上8点半 复盘", TODAY).dueTime, "20:30");
  assert.equal(parseQuickAdd("今晚 发版", TODAY).dueTime, "20:00");
});

test("quick add reads ranges, repeats, and waiting items", () => {
  const range = parseQuickAdd("周一到周三 联调 #项目A", TODAY);
  assert.equal(range.title, "联调");
  assert.equal(range.start, "2026-11-02");
  assert.equal(range.due, "2026-11-04");
  const weekly = parseQuickAdd("每周五 写周报", TODAY);
  assert.equal(weekly.repeat, "weekly");
  assert.equal(weekly.due, "2026-10-30");
  assert.equal(weekly.title, "写周报");
  const waiting = parseQuickAdd("等设计稿 @老王", TODAY);
  assert.equal(waiting.status, "waiting");
  assert.equal(waiting.person, "老王");
  assert.equal(parseQuickAdd("!! 整理需求", TODAY).priority, 2);
  assert.equal(parseQuickAdd("整理需求 !低", TODAY).priority, 1);
  assert.equal(parseQuickAdd("整理需求", TODAY).title, "整理需求");
});

test("dates resolve relative to today", () => {
  assert.equal(resolveDate("明天", TODAY), "2026-10-29");
  assert.equal(resolveDate("周一", TODAY), "2026-11-02");
  assert.equal(resolveDate("周三", TODAY), TODAY);
  assert.equal(resolveDate("本周一", TODAY), "2026-10-26");
  assert.equal(resolveDate("下周五", TODAY), "2026-11-06");
  assert.equal(resolveDate("周日", TODAY), "2026-11-01");
  assert.equal(resolveDate("11月3日", TODAY), "2026-11-03");
  assert.equal(resolveDate("1月5号", TODAY), "2027-01-05");
  assert.equal(resolveDate("5号", TODAY), "2026-11-05");
  assert.equal(resolveDate("3天后", TODAY), "2026-10-31");
  assert.equal(resolveDate("月底", TODAY), "2026-10-31");
  assert.equal(dueLabel("2026-10-27", TODAY), "昨天");
  assert.equal(dueLabel("2026-10-31", TODAY), "周六");
});

test("repeats roll forward and skip weekends for workdays", () => {
  assert.equal(nextDue("weekdays", "2026-10-30"), "2026-11-02");
  assert.equal(nextDue("monthly", "2026-01-31"), "2026-02-28");
  const item: Todo = { ...blankTodo(1), title: "日报", repeat: "daily", due: "2026-10-20" };
  const { done, next } = complete(item, 2, TODAY);
  assert.equal(done.status, "done");
  assert.equal(next?.due, "2026-10-29");
  assert.notEqual(next?.id, item.id);
});

test("today view and stats bucket items", () => {
  const now = new Date(2026, 9, 28, 16, 5).getTime();
  const make = (patch: Partial<Todo>): Todo => ({ ...blankTodo(now), ...patch, id: String(Math.random()) });
  const items = [
    make({ title: "报销", due: "2026-10-27" }),
    make({ title: "评审", due: TODAY }),
    make({ title: "联调", start: "2026-10-26", due: "2026-10-30" }),
    make({ title: "等设计稿", status: "waiting" }),
    make({ title: "晨会", status: "done", doneAt: now }),
    make({ title: "下周", due: "2026-11-05" }),
  ];
  const sections = todaySections(items, TODAY, true);
  assert.deepEqual(
    sections.map((section) => [section.key, section.items.map((item) => item.title)]),
    [
      ["overdue", ["报销"]],
      ["today", ["评审", "联调"]],
      ["waiting", ["等设计稿"]],
      ["done", ["晨会"]],
    ],
  );
  assert.deepEqual(stats(items, TODAY, 1), { todayDone: 1, todayTotal: 2, overdue: 1, waiting: 1, weekDone: 1 });
  const store = emptyStore();
  const grouped = listSections(items, { ...store.prefs, groupBy: "due" }, TODAY);
  assert.deepEqual(
    grouped.map((section) => section.label),
    ["逾期", "今天", "本周", "以后", "无日期", "已完成"].filter((label) => grouped.some((s) => s.label === label)),
  );
  const report = weeklyReport(items, TODAY, 1);
  assert.match(report, /已完成\n【其他】\n1\. 晨会/);
  assert.match(report, /下周计划\n1\. 下周（11月5日）/);
});

test("off-work countdown", () => {
  assert.equal(offWorkLabel(new Date(2026, 9, 28, 16, 5), "18:00"), "距下班 1小时55分");
  assert.equal(offWorkLabel(new Date(2026, 9, 28, 18, 5), "18:00"), "已下班");
  assert.equal(offWorkLabel(new Date(2026, 9, 31, 10, 0), "18:00"), "");
});
