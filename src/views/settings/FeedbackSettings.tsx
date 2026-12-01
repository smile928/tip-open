import { useEffect, useState } from "react";
import {
  cloudAccount,
  cloudErrorMessage,
  cloudFeedbackFollow,
  cloudFeedbackList,
  cloudFeedbackSeen,
  cloudFeedbackSubmit,
  isTauri,
  type FeedbackItem,
} from "../../api";
import { useNotice } from "../../notice";
import { Group } from "./rows";

const DRAFT_KEY = "tip.feedback.draft";
const MAX_BODY = 2000;
const LIST_LIMIT = 10;

type Kind = "bug" | "request";

function readDraft(): { kind: Kind; content: string } {
  try {
    const raw = sessionStorage.getItem(DRAFT_KEY);
    if (!raw) return { kind: "bug", content: "" };
    const parsed = JSON.parse(raw) as { kind?: string; content?: string };
    return {
      kind: parsed.kind === "request" ? "request" : "bug",
      content: typeof parsed.content === "string" ? parsed.content.slice(0, MAX_BODY) : "",
    };
  } catch {
    return { kind: "bug", content: "" };
  }
}

function formatTime(value: string) {
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return value;
  const month = date.getMonth() + 1;
  const day = date.getDate();
  const hours = String(date.getHours()).padStart(2, "0");
  const minutes = String(date.getMinutes()).padStart(2, "0");
  return `${month}月${day}日 ${hours}:${minutes}`;
}

function statusText(status: FeedbackItem["status"]) {
  if (status === "replied") return "已回复";
  if (status === "closed") return "已结束";
  return "待回复";
}

function latest(records: FeedbackItem[]) {
  return [...records].sort((a, b) => Date.parse(b.createdAt) - Date.parse(a.createdAt)).slice(0, LIST_LIMIT);
}

export function FeedbackSettings({ onManageAccount, onRead }: { onManageAccount: () => void; onRead: () => void }) {
  const notify = useNotice();
  const draft = readDraft();
  const [kind, setKind] = useState<Kind>(draft.kind);
  const [content, setContent] = useState(draft.content);
  const [signedIn, setSignedIn] = useState<boolean | null>(null);
  const [records, setRecords] = useState<FeedbackItem[] | null>(null);
  const [sending, setSending] = useState(false);
  const [extraId, setExtraId] = useState("");
  const [extra, setExtra] = useState("");

  useEffect(() => {
    sessionStorage.setItem(DRAFT_KEY, JSON.stringify({ kind, content }));
  }, [kind, content]);

  useEffect(() => {
    let cancelled = false;
    void (async () => {
      if (!isTauri()) {
        if (!cancelled) setSignedIn(false);
        return;
      }
      try {
        const account = await cloudAccount();
        if (cancelled) return;
        setSignedIn(account.signedIn);
        if (!account.signedIn) return;
        const page = await cloudFeedbackList();
        if (cancelled) return;
        setRecords(page.records);
        if (page.unread > 0) {
          try {
            await cloudFeedbackSeen();
          } catch (error) {
            if (!cancelled) notify(cloudErrorMessage(error), "err");
            return;
          }
        }
        if (!cancelled) onRead();
      } catch (error) {
        if (!cancelled) {
          setRecords([]);
          notify(cloudErrorMessage(error), "err");
        }
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [notify, onRead]);

  function choose(next: Kind) {
    setKind(next);
  }

  async function submit() {
    const text = content.trim();
    if (!text || sending) return;
    if (!signedIn) {
      notify("登录后才能提交，方便我们回复你", "info");
      onManageAccount();
      return;
    }
    setSending(true);
    try {
      await cloudFeedbackSubmit(kind, text);
      setContent("");
      const page = await cloudFeedbackList();
      setRecords(page.records);
      notify("已提交", "ok");
    } catch (error) {
      notify(cloudErrorMessage(error), "err");
    } finally {
      setSending(false);
    }
  }

  async function sendExtra(id: string) {
    const text = extra.trim();
    if (!text || sending) return;
    setSending(true);
    try {
      const next = await cloudFeedbackFollow(id, text);
      setRecords((current) => (current ?? []).map((item) => (item.id === id ? next : item)));
      setExtra("");
      setExtraId("");
      notify("已补充", "ok");
    } catch (error) {
      notify(cloudErrorMessage(error), "err");
    } finally {
      setSending(false);
    }
  }

  const count = content.trim().length;
  const shown = records ? latest(records) : [];

  if (signedIn === null) {
    return <p className="feedback-empty">正在加载…</p>;
  }

  if (!signedIn) {
    return (
      <div className="feedback-gate">
        <p>请先登录</p>
        <button type="button" className="primary" onClick={onManageAccount}>
          前往登录
        </button>
      </div>
    );
  }

  return (
    <>
      <Group title="写反馈" foot="回复会出现在下面。">
        <form
          className="feedback-form"
          onSubmit={(event) => {
            event.preventDefault();
            void submit();
          }}
        >
          <div className="feedback-kinds" role="group" aria-label="反馈类型">
            <button type="button" aria-pressed={kind === "bug"} onClick={() => choose("bug")}>
              Bug 反馈
            </button>
            <button type="button" aria-pressed={kind === "request"} onClick={() => choose("request")}>
              需求反馈
            </button>
          </div>
          <textarea
            value={content}
            maxLength={MAX_BODY}
            placeholder={kind === "bug" ? "哪一步出了问题，你期望的结果是什么" : "希望 Tip 增加什么，用来做什么"}
            onChange={(event) => setContent(event.target.value)}
          />
          <div className="feedback-form-actions">
            <span className="set-hint">
              {count}/{MAX_BODY}
            </span>
            <button type="submit" className="primary" disabled={sending || count === 0}>
              提交
            </button>
          </div>
        </form>
      </Group>

      <Group title="我的反馈">
        {records === null ? (
          <p className="feedback-empty">正在加载…</p>
        ) : shown.length === 0 ? (
          <p className="feedback-empty">还没有反馈</p>
        ) : (
          shown.map((item) => (
            <article key={item.id} className="feedback-item">
              <div className="feedback-item-head">
                <time dateTime={item.createdAt}>{formatTime(item.createdAt)}</time>
                <span className="feedback-meta">{item.kind === "bug" ? "Bug" : "需求"}</span>
                <span className={item.status === "replied" ? "feedback-meta is-replied" : "feedback-meta"}>
                  {statusText(item.status)}
                </span>
                {item.status !== "closed" && (
                  <button
                    type="button"
                    className="feedback-more"
                    onClick={() => {
                      setExtraId((current) => (current === item.id ? "" : item.id));
                      setExtra("");
                    }}
                  >
                    补充说明
                  </button>
                )}
              </div>
              {item.messages.map((message, index) =>
                message.role === "admin" ? (
                  <div key={message.id} className={message.unseen ? "feedback-reply is-new" : "feedback-reply"}>
                    <span>官方回复</span>
                    <p>{message.body}</p>
                  </div>
                ) : (
                  <p key={message.id} className="feedback-body">
                    {index > 0 && <span>补充 · </span>}
                    {message.body}
                  </p>
                ),
              )}
              {item.status !== "closed" && extraId === item.id && (
                  <div className="feedback-extra">
                    <textarea
                      value={extra}
                      maxLength={MAX_BODY}
                      placeholder="补充说明"
                      onChange={(event) => setExtra(event.target.value)}
                    />
                    <div className="feedback-form-actions">
                      <button type="button" onClick={() => setExtraId("")}>
                        取消
                      </button>
                      <button
                        type="button"
                        className="primary"
                        disabled={sending || extra.trim().length === 0}
                        onClick={() => void sendExtra(item.id)}
                      >
                        发送
                      </button>
                    </div>
                  </div>
                )}
            </article>
          ))
        )}
      </Group>
    </>
  );
}
