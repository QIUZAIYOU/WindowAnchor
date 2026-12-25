/* Resolves the saved or system theme before the first paint; app.js re-applies after boot. */
(() => {
  const KEY = "wa-theme";
  const media = window.matchMedia ? window.matchMedia("(prefers-color-scheme: dark)") : { matches: false };
  const normalize = (value) => (value === "light" || value === "dark" ? value : "system");
  const readPref = () => {
    try { return normalize(localStorage.getItem(KEY)); } catch (_) { return "system"; }
  };
  const resolve = (pref) => (pref === "dark" || (pref === "system" && media.matches) ? "dark" : "light");
  const apply = (pref) => {
    const next = normalize(pref);
    const theme = resolve(next);
    const root = document.documentElement;
    root.dataset.theme = theme;
    root.dataset.themePref = next;
    root.style.colorScheme = theme;
    return theme;
  };
  apply(readPref());
  window.WATheme = { KEY, media, normalize, readPref, resolve, apply };
})();
