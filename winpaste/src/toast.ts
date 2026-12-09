// Notification temporaire « Copié » / « Coupé » / « Collé ». La fenêtre est pilotée par le côté Rust,
// qui la place, l'affiche puis la masque ; cette page ne fait que l'habiller.
import "@fontsource-variable/plus-jakarta-sans";
import "./styles.css";
import "./toast.css";

type ToastPayload = {
  kind: "copy" | "cut" | "paste";
  label: string;
  detail: string;
  theme: "auto" | "light" | "dark";
};

const pill = document.getElementById("toast") as HTMLDivElement;
const label = pill.querySelector(".toast-label") as HTMLElement;
const detail = pill.querySelector(".toast-detail") as HTMLElement;

declare global {
  interface Window {
    __toast?: (p: ToastPayload) => void;
  }
}

window.__toast = (p) => {
  if (p.theme === "light" || p.theme === "dark") {
    document.documentElement.dataset.theme = p.theme;
  } else {
    delete document.documentElement.dataset.theme;
  }
  label.textContent = p.label;
  detail.textContent = p.detail;
  detail.hidden = !p.detail;
  pill.className = `toast-pill ${p.kind}`;
  pill.hidden = false;
  // Relance l'animation à chaque notification, même si la précédente est encore visible.
  pill.style.animation = "none";
  void pill.offsetWidth;
  pill.style.animation = "";
};
