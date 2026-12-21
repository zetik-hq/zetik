(function () {
  var STORAGE_KEY = "zetik.theme";
  var theme = "dark";
  try {
    var stored = window.localStorage.getItem(STORAGE_KEY);
    if (stored === "light" || stored === "dark") {
      theme = stored;
    }
  } catch (_err) {
    // Ignore storage access errors in sandboxed contexts.
  }
  var root = document.documentElement;
  root.dataset.theme = theme;
  root.classList.toggle("dark", theme === "dark");
})();
