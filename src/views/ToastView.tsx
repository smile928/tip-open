import { useEffect, useState } from "react";
import { hideCurrentWindow, isTauri, onToast, pendingToast } from "../api";

export function ToastView() {
  const [message, setMessage] = useState(isTauri() ? "" : "已复制识别文字");

  useEffect(() => {
    if (!isTauri()) return;
    let timer = 0;
    let unlisten = () => {};
    const show = (next: string) => {
      if (!next.trim()) return;
      setMessage(next);
      window.clearTimeout(timer);
      timer = window.setTimeout(() => {
        void hideCurrentWindow();
      }, 1700);
    };
    void pendingToast().then((pending) => {
      if (pending) show(pending);
    });
    void onToast(show).then((stop) => {
      unlisten = stop;
    });
    return () => {
      unlisten();
      window.clearTimeout(timer);
    };
  }, []);

  if (!message) return <div className="toast-root" />;

  return (
    <div className="toast-root">
      <p className="toast-card" role="status">
        {message}
      </p>
    </div>
  );
}
