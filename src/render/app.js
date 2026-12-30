// Conveniences only: every link on this page works without this script.
(() => {
  const $ = (id) => document.getElementById(id);
  const root = document.documentElement;
  const store = (k, v) => { try { return v === undefined ? localStorage.getItem(k) : localStorage.setItem(k, v); } catch { return null; } };

  root.dataset.theme = store("cyof-theme") || (matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light");
  $("theme").onclick = () => store("cyof-theme", (root.dataset.theme = root.dataset.theme === "dark" ? "light" : "dark"));
  $("menu").onclick = () => $("side").classList.toggle("open");
  for (const el of document.querySelectorAll("[data-js]")) el.hidden = false;

  const here = () => {
    let id = location.hash.slice(1);
    try { id = decodeURIComponent(id); } catch { /* keep as is */ }
    return id && $(id);
  };

  // The trail: where this walk has been. Stepping back shortens it.
  const key = "cyof-trail:" + document.title;
  let trail = [];
  try { trail = JSON.parse(sessionStorage.getItem(key)) || []; } catch { /* start fresh */ }
  const draw = () => {
    $("trail").replaceChildren(...trail.map(([hash, name]) => Object.assign(document.createElement("a"), { href: hash, textContent: name })));
    $("trail").scrollLeft = 1e6;
    $("clear").hidden = trail.length < 2;
    try { sessionStorage.setItem(key, JSON.stringify(trail)); } catch { /* private mode */ }
  };
  const visit = () => {
    const el = here();
    $("side").classList.remove("open");
    if (!el || el.id === "top") return draw();
    for (let d = el.closest("details"); d; d = d.parentElement.closest("details")) d.open = true;
    if (!el.dataset.n) return draw();
    const at = trail.findIndex((t) => t[0] === location.hash);
    if (at >= 0) trail.length = at + 1;
    else trail.push([location.hash, el.dataset.n]);
    trail = trail.slice(-40);
    draw();
  };
  addEventListener("hashchange", visit);
  $("clear").onclick = () => { trail = trail.slice(-1); draw(); };
  visit();

  // Highlight the file being read.
  const links = new Map([...document.querySelectorAll("#side a[data-f]")].map((a) => [a.dataset.f, a]));
  let current;
  const seen = new IntersectionObserver((entries) => {
    for (const e of entries) {
      if (!e.isIntersecting) continue;
      current?.classList.remove("here");
      current = links.get(e.target.id);
      current?.classList.add("here");
    }
  }, { rootMargin: "-10% 0px -85% 0px" });
  for (const f of document.querySelectorAll(".file")) seen.observe(f);

  // Search: names first, then paths. Whitespace separates terms.
  let index;
  const build = () => [...document.querySelectorAll("main [data-n]")].map((el) => ({
    id: el.id, name: el.dataset.n, kind: el.dataset.k, low: el.dataset.n.toLowerCase(), all: el.id.toLowerCase(),
  }));
  const score = (e, terms) => {
    let s = 0;
    for (const t of terms) {
      const last = e.low.split(/::|\.(?=\w+$)/).pop();
      if (e.low === t || last === t) s += 0;
      else if (last.startsWith(t)) s += 1;
      else if (e.low.includes(t)) s += 2;
      else if (e.all.includes(t)) s += 4;
      else return Infinity;
    }
    return s + e.low.length / 1000;
  };
  const q = $("q"), hits = $("hits");
  let pick = 0;
  const select = (n) => {
    const all = hits.querySelectorAll("a");
    if (!all.length) return;
    pick = (n + all.length) % all.length;
    all.forEach((a, i) => a.setAttribute("aria-selected", i === pick));
    all[pick].scrollIntoView({ block: "nearest" });
  };
  const close = () => { hits.hidden = true; };
  q.oninput = () => {
    const terms = q.value.toLowerCase().split(/\s+/).filter(Boolean);
    if (!terms.length) return close();
    index ??= build();
    const found = index.map((e) => [score(e, terms), e]).filter((x) => x[0] < Infinity).sort((a, b) => a[0] - b[0]);
    hits.replaceChildren(...found.slice(0, 50).map(([, e]) => {
      const li = document.createElement("li"), a = document.createElement("a");
      a.href = "#" + encodeURI(e.id).replaceAll("#", "%23");
      for (const [c, t] of [["k", e.kind], ["mono t-" + e.kind, e.name], ["dim", e.kind === "file" ? "" : e.id.split("::")[0]]])
        a.append(Object.assign(document.createElement("span"), { className: c, textContent: t }));
      a.onclick = close;
      li.append(a);
      return li;
    }));
    const note = found.length ? (found.length > 50 ? `First 50 of ${found.length} matches` : "") : "No file or item has that name.";
    if (note) hits.append(Object.assign(document.createElement("p"), { className: "dim", textContent: note }));
    hits.hidden = false;
    select(0);
  };
  q.onkeydown = (e) => {
    if (e.key === "ArrowDown") select(pick + 1);
    else if (e.key === "ArrowUp") select(pick - 1);
    else if (e.key === "Enter") hits.querySelectorAll("a")[pick]?.click(), q.blur();
    else if (e.key === "Escape") close(), q.blur();
    else return;
    e.preventDefault();
  };
  addEventListener("click", (e) => { if (!$("find").contains(e.target)) close(); });
  addEventListener("keydown", (e) => {
    if (e.ctrlKey || e.metaKey || e.altKey || /^(INPUT|TEXTAREA|SELECT)$/.test(document.activeElement?.tagName)) return;
    if (e.key === "/" || e.key === "s" || e.key === "S") { e.preventDefault(); q.focus(); q.select(); }
  });
})();
