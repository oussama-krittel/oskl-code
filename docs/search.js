// The docs' search: every section of every page, read once from search-index.json, found by
// all the words typed. ↑ ↓ pick, Enter opens, Esc closes, / starts a search.
(function () {
  const box = document.getElementById("search"), out = document.getElementById("results");
  let index = null, picked = 0;
  const load = () => index ? Promise.resolve(index) : fetch("search-index.json").then(r => r.json()).then(i => (index = i));
  const esc = s => s.replace(/[&<>"]/g, c => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[c]));
  function show() {
    const words = box.value.toLowerCase().split(/\s+/).filter(Boolean);
    if (!words.length) { out.hidden = true; return; }
    load().then(all => {
      const hits = all.map(s => {
        const head = (s.heading || s.title).toLowerCase(), text = s.text.toLowerCase();
        if (!words.every(w => head.includes(w) || text.includes(w) || s.title.toLowerCase().includes(w))) return null;
        const score = words.reduce((n, w) => n + (head.includes(w) ? 3 : 0) + (text.includes(w) ? 1 : 0), 0);
        const at = Math.max(0, text.indexOf(words[0]) - 40);
        return { s, score, snippet: (at ? "…" : "") + s.text.slice(at, at + 130) + "…" };
      }).filter(Boolean).sort((a, b) => b.score - a.score).slice(0, 12);
      picked = 0;
      out.innerHTML = hits.length ? hits.map((h, i) =>
        `<a href="${h.s.page}${h.s.anchor ? "#" + h.s.anchor : ""}"${i ? "" : ' class="on"'}>${esc(h.s.heading || h.s.title)}<small>${esc(h.s.title)} · ${esc(h.snippet)}</small></a>`
      ).join("") : "<p>Nothing found. Try fewer words.</p>";
      out.hidden = false;
    });
  }
  box.addEventListener("input", show);
  box.addEventListener("focus", () => { load(); if (box.value) show(); });
  box.addEventListener("keydown", e => {
    const links = [...out.querySelectorAll("a")];
    if (e.key === "Escape") { out.hidden = true; box.blur(); }
    if (!links.length) return;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      picked = (picked + (e.key === "ArrowDown" ? 1 : links.length - 1)) % links.length;
      links.forEach((a, i) => a.classList.toggle("on", i === picked));
      links[picked].scrollIntoView({ block: "nearest" });
    }
    if (e.key === "Enter") location.href = links[picked].href;
  });
  document.addEventListener("click", e => { if (!out.contains(e.target) && e.target !== box) out.hidden = true; });
  document.addEventListener("keydown", e => { if (e.key === "/" && document.activeElement !== box) { e.preventDefault(); box.focus(); } });
})();
