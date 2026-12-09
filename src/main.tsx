import React from "react";
import ReactDOM from "react-dom/client";
import "@fontsource-variable/inter";
import "@fontsource-variable/onest";
import "@fontsource-variable/jetbrains-mono";
import "./styles/globals.css";
import { App } from "./app/App";
import { useUi } from "./store/ui";

if (import.meta.env.DEV) {
  Object.defineProperty(window, "__toku", {
    value: { useUi },
    configurable: true,
  });
}

const root = document.getElementById("root");
if (!root) throw new Error("Root element #root is missing");

ReactDOM.createRoot(root).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
