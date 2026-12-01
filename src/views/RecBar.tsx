import { useEffect, useState } from "react";
import {
  boardToggle,
  recorderAudio,
  recorderPause,
  recorderState,
  recorderStop,
  type RecorderState,
} from "../api";
import { CloseIcon, MicIcon, PauseIcon, PenIcon, PlayIcon, SpeakerIcon, StopIcon } from "./icons";

function clock(ms: number): string {
  const total = Math.floor(ms / 1000);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  const mm = String(m).padStart(2, "0");
  const ss = String(s).padStart(2, "0");
  return h > 0 ? `${h}:${mm}:${ss}` : `${mm}:${ss}`;
}

/** 录屏 control bar. Excluded from capture, so it never shows in the video. */
export function RecBar() {
  const [state, setState] = useState<RecorderState>({
    recording: true,
    elapsedMs: 0,
    paused: false,
    system: true,
    mic: false,
    countdown: 3,
  });

  useEffect(() => {
    let alive = true;
    const tick = () =>
      void recorderState()
        .then((next) => {
          if (alive) setState(next);
        })
        .catch((err) => console.error("[recbar] state", err));
    tick();
    const timer = window.setInterval(tick, 250);
    return () => {
      alive = false;
      window.clearInterval(timer);
    };
  }, []);

  async function togglePause() {
    setState({ ...state, paused: !state.paused });
    await recorderPause(!state.paused);
  }

  async function toggleSystem() {
    setState({ ...state, system: !state.system });
    await recorderAudio({ system: !state.system });
  }

  async function toggleMic() {
    setState({ ...state, mic: !state.mic });
    await recorderAudio({ mic: !state.mic });
  }

  return (
    <div className="rec-bar">
      <div className="rec-time" data-tauri-drag-region title="拖动">
        <span
          className={state.countdown > 0 ? "rec-dot is-ready" : state.paused ? "rec-dot is-paused" : "rec-dot"}
          data-tauri-drag-region
        />
        <span data-tauri-drag-region>{state.countdown > 0 ? `${state.countdown} 秒后开始` : clock(state.elapsedMs)}</span>
      </div>
      <button
        type="button"
        className="rec-btn"
        title={state.paused ? "继续" : "暂停"}
        onClick={() => void togglePause()}
      >
        {state.paused ? <PlayIcon /> : <PauseIcon />}
      </button>
      <button type="button" className="rec-btn" title="画笔（屏幕画板）" onClick={() => void boardToggle()}>
        <PenIcon />
      </button>
      <button
        type="button"
        className={state.system ? "rec-btn is-on" : "rec-btn is-off"}
        title={state.system ? "系统声音：开" : "系统声音：关"}
        onClick={() => void toggleSystem()}
      >
        <SpeakerIcon off={!state.system} />
      </button>
      <button
        type="button"
        className={state.mic ? "rec-btn is-on" : "rec-btn is-off"}
        title={state.mic ? "麦克风：开" : "麦克风：关"}
        onClick={() => void toggleMic()}
      >
        <MicIcon off={!state.mic} />
      </button>
      <span className="rec-sep" />
      <button type="button" className="rec-btn rec-stop" title="停止并保存" onClick={() => void recorderStop(true)}>
        <StopIcon size={16} />
        <span>完成</span>
      </button>
      <button type="button" className="rec-btn" title="放弃这段录屏" onClick={() => void recorderStop(false)}>
        <CloseIcon />
      </button>
    </div>
  );
}
