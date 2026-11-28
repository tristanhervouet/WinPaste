// Assemble la galerie d'icônes (galerie.html) à partir des fichiers SVG de ce dossier.
// Utilisation : node build-gallery.mjs
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const dir = dirname(fileURLToPath(import.meta.url));
const svgUri = (f) => "data:image/svg+xml;base64," + readFileSync(join(dir, f)).toString("base64");
const pngUri = (p) => "data:image/png;base64," + readFileSync(p).toString("base64");

const concepts = [
  { id: "A", file: "a-verre.svg", name: "Verre", mood: "Le presse-papier d'aujourd'hui, en plus soigné : dégradé vert canard, halo pêche, reflet de verre et ombre portée.", good: "Se reconnaît tout de suite, proche de l'identité Aurora.", watch: "Reste le plus classique des six." },
  { id: "B", file: "b-cartes.svg", name: "Cartes", mood: "Trois cartes empilées, pêche, ciel et blanc : on voit l'historique avant de voir le presse-papier.", good: "Raconte la fonction principale. Très lisible dès 32 px.", watch: "Moins évident comme « presse-papier » pour un nouvel utilisateur." },
  { id: "C", file: "c-trait.svg", name: "Trait", mood: "Fond nuit, presse-papier en contour menthe et chevron pêche qui évoque le collage.", good: "Look moderne, très net en petit et sur les barres des tâches sombres.", watch: "Sur fond clair, la tuile sombre est plus lourde." },
  { id: "D", file: "d-orbe.svg", name: "Orbe", mood: "Bille de verre aux couleurs Aurora avec le presse-papier blanc au centre. Seule forme ronde.", good: "La plus originale, parfaite dans la zone de notification.", watch: "Les icônes rondes se distinguent des icônes carrées de Windows." },
  { id: "E", file: "e-double-v.svg", name: "Double V", mood: "Un W construit avec deux chevrons de collage et une pince pêche. Tuile claire.", good: "C'est une marque, pas un pictogramme : elle porte le nom WinPaste.", watch: "Le lien avec le presse-papier est plus abstrait." },
  { id: "F", file: "f-dossier.svg", name: "Dossier", mood: "Une feuille à pince qui dépasse d'un dossier teal : presse-papier et dossiers en une image.", good: "Résume les deux idées du logiciel.", watch: "Plus de détails : le plus chargé à 16 px." },
];

const current = pngUri(join(dir, "..", "..", "src-tauri", "icons", "128x128.png"));
const cards = [
  ...concepts.map((c) => ({ ...c, src: svgUri(c.file) })),
  { id: "0", name: "Actuelle", src: current, mood: "L'icône générée au début du projet, pour comparer.", good: "", watch: "", current: true },
];

const sizes = [40, 32, 24, 16];
const card = (c) => `
  <article class="card${c.current ? " is-current" : ""}">
    <div class="stage"><img src="${c.src}" width="144" height="144" alt="Icône ${c.name}"></div>
    <div class="info">
      <h3><span class="letter">${c.id}</span>${c.name}</h3>
      <p>${c.mood}</p>
      ${c.good ? `<p class="pc"><b>Points forts</b>${c.good}</p><p class="pc"><b>À surveiller</b>${c.watch}</p>` : ""}
    </div>
    <div class="sizes">
      <div class="tile light" aria-label="Sur fond clair">${sizes.map((s) => `<img src="${c.src}" width="${s}" height="${s}" alt="">`).join("")}</div>
      <div class="tile dark" aria-label="Sur fond sombre">${sizes.map((s) => `<img src="${c.src}" width="${s}" height="${s}" alt="">`).join("")}</div>
    </div>
  </article>`;

const html = `<title>Icônes WinPaste</title>
<meta name="claude:viewport-fit-sides" content="cover">
<link rel="preconnect" href="https://fonts.googleapis.com">
<link rel="preconnect" href="https://fonts.gstatic.com" crossorigin>
<link rel="stylesheet" href="https://fonts.googleapis.com/css2?family=Plus+Jakarta+Sans:wght@400;500;700&family=Geist+Mono:wght@500&display=swap">
<style>
/* Mise en page : en-tête, puis grille de cartes (grand aperçu, description, tailles réelles sur fond clair et sombre) */
:root{
  --bg:#F4F6F8; --surface:#FFFFFF; --fg:#16202A; --muted:#5A6672; --line:#DFE5EA; --accent:#0F766E; --accent-soft:#DDF2EE;
  --stage:#EEF2F5; --tile-light:#FFFFFF; --tile-dark:#1B2430;
  --font:"Plus Jakarta Sans",system-ui,-apple-system,"Segoe UI",sans-serif; --mono:"Geist Mono",ui-monospace,Consolas,monospace;
}
@media (prefers-color-scheme: dark){:root:not([data-theme="light"]){
  --bg:#0E141B; --surface:#161E27; --fg:#E6ECF2; --muted:#9AA7B4; --line:#273341; --accent:#3FD0BD; --accent-soft:#16332F;
  --stage:#1D2733; --tile-light:#F2F5F7; --tile-dark:#0B1016; color-scheme:dark}}
:root[data-theme="dark"]{
  --bg:#0E141B; --surface:#161E27; --fg:#E6ECF2; --muted:#9AA7B4; --line:#273341; --accent:#3FD0BD; --accent-soft:#16332F;
  --stage:#1D2733; --tile-light:#F2F5F7; --tile-dark:#0B1016; color-scheme:dark}
*{box-sizing:border-box}
body{background:var(--bg);color:var(--fg);font-family:var(--font);font-size:15px;line-height:1.55;margin:0;
  padding-left:max(16px,env(safe-area-inset-left,0px));padding-right:max(16px,env(safe-area-inset-right,0px));padding-block:40px 64px}
.wrap{max-width:1180px;margin:0 auto;display:flex;flex-direction:column;gap:32px}
header{display:flex;flex-direction:column;gap:10px;max-width:720px}
.eyebrow{font-size:.74rem;letter-spacing:.09em;text-transform:uppercase;color:var(--muted);font-weight:700}
h1{font-size:clamp(1.9rem,4.5vw,2.8rem);line-height:1.1;margin:0;letter-spacing:-.02em;text-wrap:balance}
header p{margin:0;color:var(--muted);font-size:1.05rem}
.grid{display:grid;gap:20px;grid-template-columns:repeat(auto-fill,minmax(min(100%,340px),1fr))}
.card{background:var(--surface);border:1px solid var(--line);border-radius:20px;overflow:hidden;display:flex;flex-direction:column;min-width:0}
.card.is-current{border-style:dashed;background:transparent}
.stage{background:var(--stage);display:grid;place-items:center;padding:28px 0}
.info{padding:18px 20px 6px;display:flex;flex-direction:column;gap:8px}
h3{margin:0;font-size:1.2rem;display:flex;align-items:center;gap:10px}
.letter{display:inline-grid;place-items:center;width:26px;height:26px;border-radius:8px;background:var(--accent-soft);color:var(--accent);font-family:var(--mono);font-size:.8rem}
.info p{margin:0;font-size:.92rem;color:var(--muted)}
.pc{display:flex;flex-direction:column;gap:1px}
.pc b{font-size:.7rem;letter-spacing:.07em;text-transform:uppercase;color:var(--fg)}
.sizes{display:grid;grid-template-columns:1fr 1fr;gap:0;margin-top:auto}
.tile{display:flex;align-items:flex-end;gap:8px;padding:16px 14px;min-width:0;flex-wrap:nowrap;overflow:hidden}
.tile.light{background:var(--tile-light)}
.tile.dark{background:var(--tile-dark)}
.tile img{display:block}
footer{color:var(--muted);font-size:.9rem;max-width:720px}
code{font-family:var(--mono);font-size:.85em;background:var(--accent-soft);padding:1px 6px;border-radius:5px}
</style>
<div class="wrap">
  <header>
    <span class="eyebrow">Identité visuelle</span>
    <h1>Six icônes pour WinPaste</h1>
    <p>Chaque proposition est montrée en grand, puis à la taille réelle de la barre des tâches (32, 24 et 16 px) sur fond clair et sur fond sombre. L'icône actuelle est en pointillés pour comparer.</p>
  </header>
  <section class="grid" aria-label="Propositions d'icônes">${cards.map(card).join("")}
  </section>
  <footer>Les fichiers sources sont dans <code>winpaste/design/icons/</code>. Dites-moi la lettre de votre favorite (ou un mélange, par exemple le fond de D avec le dessin de B) et je l'applique à l'application, à la zone de notification et à l'installateur.</footer>
</div>
`;
writeFileSync(join(dir, "galerie.html"), html);
console.log("galerie.html écrite,", html.length, "octets");
