import { createContext, useCallback, useContext, useMemo, useState, type ReactNode } from "react";

type Tone = "ok" | "err" | "info";

type Item = {
  id: number;
  text: string;
  tone: Tone;
  leaving: boolean;
};

type Push = (text: string, tone?: Tone) => void;

const NoticeContext = createContext<Push>(() => {});

let nextId = 1;

/** Slide a short message in from the window's top-right. Field hints stay inline. */
export function useNotice(): Push {
  return useContext(NoticeContext);
}

export function NoticeProvider({ children }: { children: ReactNode }) {
  const [items, setItems] = useState<Item[]>([]);

  const push = useCallback<Push>((text, tone = "info") => {
    const id = nextId++;
    const item = { id, text, tone, leaving: false };
    setItems((current) => [...current.slice(-2), item]);
    window.setTimeout(() => {
      setItems((current) => current.map((entry) => (entry.id === id ? { ...entry, leaving: true } : entry)));
    }, tone === "err" ? 4200 : 3200);
    window.setTimeout(() => {
      setItems((current) => current.filter((entry) => entry.id !== id));
    }, tone === "err" ? 4420 : 3420);
  }, []);

  const value = useMemo(() => push, [push]);

  return (
    <NoticeContext.Provider value={value}>
      {children}
      <div className="notice-stack" aria-live="polite">
        {items.map((item, index) => (
          <p
            key={item.id}
            className={`notice-card tone-${item.tone}${item.leaving ? " is-leaving" : ""}`}
            style={{ animationDelay: `${index * 40}ms` }}
            role="status"
          >
            {item.text}
          </p>
        ))}
      </div>
    </NoticeContext.Provider>
  );
}
