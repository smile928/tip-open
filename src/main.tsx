import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { isTauri, loadConfig, onConfigChanged } from "./api";
import { applyTheme, cachedTheme } from "./theme";
import "./styles.css";

applyTheme(cachedTheme());
void loadConfig().then((config) => applyTheme(config.theme));
void onConfigChanged((config) => applyTheme(config.theme));

// The webview's own right-click menu (Back, Reload, Inspect) is not part of
// Tip. Views with a right-click action handle the event themselves; this
// listener runs after them, in the bubble phase, and only removes the default.
if (isTauri()) {
  window.addEventListener("contextmenu", (event) => event.preventDefault());
}

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
