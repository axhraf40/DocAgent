// Thème choisi dans l'interface ; sinon celui du système. Ce fichier est lu avant l'affichage de la page.
const theme = localStorage.getItem("theme");
if (theme === "light" || theme === "dark") document.documentElement.dataset.theme = theme;

// Bouton officiel de Google. Il rend un jeton signé, que le serveur vérifie ensuite.
addEventListener("DOMContentLoaded", () => {
  const target = document.querySelector(".google");
  if (!target) return;
  const script = document.createElement("script");
  script.src = "https://accounts.google.com/gsi/client?hl=fr";
  script.onerror = () => { target.textContent = "Google est injoignable. Utilisez votre adresse e-mail."; };
  script.onload = () => {
    google.accounts.id.initialize({
      client_id: target.dataset.client, nonce: target.dataset.nonce,
      callback: ({ credential }) => {
        const form = document.querySelector("#google");
        form.credential.value = credential;
        form.submit();
      },
    });
    google.accounts.id.renderButton(target, {
      theme: "outline", size: "large", text: "continue_with", logo_alignment: "left",
      locale: "fr", width: Math.min(400, Math.round(target.clientWidth) || 360),
    });
  };
  document.head.append(script);
});
