// Choisit le thème avant le premier affichage, pour éviter un éclair clair ou sombre.
(function () {
  var theme = null;
  try { theme = localStorage.getItem("theme"); } catch { /* stockage bloqué */ }
  if (theme !== "light" && theme !== "dark") theme = matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
  document.documentElement.setAttribute("data-theme", theme);
})();
