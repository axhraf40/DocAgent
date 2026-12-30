// Bouton officiel de Google. Il rend un jeton signé, que le serveur vérifie ensuite.
const target = document.querySelector(".google");
if (target) {
  const failed = () => { target.textContent = "Google est injoignable. Utilisez votre adresse e-mail."; };
  const draw = () => {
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
  const script = document.createElement("script");
  script.src = "https://accounts.google.com/gsi/client?hl=fr";
  script.onload = draw;
  script.onerror = failed;
  document.head.append(script);
}
