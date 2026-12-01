import { useEffect, useRef, useState } from "react";
import {
  checkUpdate,
  errorMessage,
  isTauri,
  onUpdate,
  onUpdateDownload,
  pendingUpdate,
  updateDownload,
  updateDownloadState,
  updateInstall,
  type UpdateDownload,
  type UpdateOffer,
} from "../../api";
import { AppIcon, PelicanMark } from "../../brand";
import { ReleaseNotes } from "./ReleaseNotes";

/** The newer version on the server, kept current by the heartbeat. */
export function usePendingUpdate(): [UpdateOffer | null, (offer: UpdateOffer | null) => void] {
  const [offer, setOffer] = useState<UpdateOffer | null>(null);
  useEffect(() => {
    let cancelled = false;
    let unlisten = () => {};
    void pendingUpdate().then((pending) => {
      if (!cancelled) setOffer(pending);
    });
    void onUpdate((next) => setOffer(next)).then((stop) => {
      if (cancelled) stop();
      else unlisten = stop;
    });
    return () => {
      cancelled = true;
      unlisten();
    };
  }, []);
  return [offer, setOffer];
}

/** The installer download, which keeps going when the card closes. */
function useUpdateDownload(): [UpdateDownload | null, (state: UpdateDownload) => void] {
  const [state, setState] = useState<UpdateDownload | null>(null);
  useEffect(() => {
    let cancelled = false;
    let unlisten = () => {};
    void updateDownloadState().then((current) => {
      if (!cancelled) setState(current);
    });
    void onUpdateDownload((next) => setState(next)).then((stop) => {
      if (cancelled) stop();
      else unlisten = stop;
    });
    return () => {
      cancelled = true;
      unlisten();
    };
  }, []);
  return [state, setState];
}

function megabytes(bytes: number): string {
  return (bytes / 1_000_000).toFixed(1);
}

function versionLabel(version: string): string {
  if (!version) return "…";
  return version === "preview" ? "预览" : `v${version}`;
}

/** Bottom of the settings sidebar: this version, NEW when a newer one waits. */
export function VersionRow({ version, offer, onOpen }: { version: string; offer: UpdateOffer | null; onOpen: () => void }) {
  return (
    <button
      type="button"
      className="settings-version"
      onClick={onOpen}
      aria-label={offer ? `Tip ${versionLabel(version)}，有新版本 v${offer.version}` : `Tip ${versionLabel(version)}`}
    >
      <PelicanMark className="settings-version-mark" size={16} />
      <span className="settings-version-text">Tip {versionLabel(version)}</span>
      {offer && <span className="settings-new">new</span>}
    </button>
  );
}

export function VersionDialog({
  version,
  offer,
  onOffer,
  onClose,
}: {
  version: string;
  offer: UpdateOffer | null;
  onOffer: (offer: UpdateOffer | null) => void;
  onClose: () => void;
}) {
  const [busy, setBusy] = useState<"" | "check" | "start" | "install">("");
  const [hint, setHint] = useState("");
  const [download, setDownload] = useUpdateDownload();
  const card = useRef<HTMLDivElement>(null);
  const current = download && offer && download.version === offer.version ? download : null;
  const phase = current?.state ?? "idle";
  const percent = current && current.total > 0 ? Math.min(100, Math.floor((current.received / current.total) * 100)) : 0;

  useEffect(() => {
    card.current?.focus();
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  async function check() {
    setBusy("check");
    setHint("");
    try {
      const result = await checkUpdate();
      if (result.state === "available") onOffer(await pendingUpdate());
      else setHint(result.message);
    } catch (error) {
      setHint(errorMessage(error));
    } finally {
      setBusy("");
    }
  }

  async function start() {
    setBusy("start");
    setHint("");
    try {
      setDownload(await updateDownload());
    } catch (error) {
      setHint(errorMessage(error));
    } finally {
      setBusy("");
    }
  }

  async function install() {
    setBusy("install");
    setHint("");
    try {
      await updateInstall();
    } catch (error) {
      setHint(errorMessage(error));
      setBusy("");
    }
  }

  return (
    <div className="version-scrim" onMouseDown={(event) => event.target === event.currentTarget && onClose()}>
      <div ref={card} className="version-card" role="dialog" aria-modal="true" aria-labelledby="version-title" tabIndex={-1}>
        <div className="version-head">
          <AppIcon className="version-mark" size={40} />
          <div>
            <p className="version-kicker">{offer ? "发现新版本" : "当前版本"}</p>
            <h2 id="version-title">
              {offer ? `v${offer.version}` : `Tip ${versionLabel(version)}`}
              {offer && <span className="settings-new">new</span>}
            </h2>
          </div>
        </div>
        {offer ? (
          <>
            <p className="version-meta">
              当前 {versionLabel(version)}
              {offer.name ? ` · ${offer.name}` : ""}
            </p>
            <div className="version-notes">
              <ReleaseNotes markdown={offer.notes} />
            </div>
            {current && phase !== "idle" && (
              <div className="version-progress" data-state={phase}>
                <div
                  className="version-bar"
                  role="progressbar"
                  aria-label="下载安装包"
                  aria-valuemin={0}
                  aria-valuemax={100}
                  aria-valuenow={phase === "ready" ? 100 : percent}
                >
                  <span style={{ width: `${phase === "ready" ? 100 : percent}%` }} />
                </div>
                <p className="version-progress-text">
                  {phase === "ready"
                    ? `安装包已下载 · ${megabytes(current.total)} MB，重启即可完成更新`
                    : phase === "failed"
                      ? current.message || "下载没有完成"
                      : current.total > 0
                        ? `正在下载 ${percent}% · ${megabytes(current.received)} / ${megabytes(current.total)} MB`
                        : `正在下载 · ${megabytes(current.received)} MB`}
                </p>
              </div>
            )}
          </>
        ) : (
          <p className="version-meta">{isTauri() ? "有新版本时，托盘里鹈鹕的嘴会变红。" : "浏览器预览不检查更新。"}</p>
        )}
        {hint && (
          <p className="version-hint" role="status">
            {hint}
          </p>
        )}
        <div className="version-actions">
          <button type="button" onClick={onClose}>
            关闭
          </button>
          {offer ? (
            phase === "ready" ? (
              <button type="button" className="version-go" onClick={() => void install()} disabled={busy !== ""}>
                {busy === "install" ? "正在重启…" : "重启并更新"}
              </button>
            ) : (
              <button
                type="button"
                className="version-go"
                onClick={() => void start()}
                disabled={busy !== "" || phase === "downloading"}
              >
                {phase === "downloading" ? "下载中…" : phase === "failed" ? "重试" : "更新"}
              </button>
            )
          ) : (
            isTauri() && (
              <button type="button" className="version-go" onClick={() => void check()} disabled={busy !== ""}>
                {busy === "check" ? "正在检查…" : "检查更新"}
              </button>
            )
          )}
        </div>
      </div>
    </div>
  );
}
