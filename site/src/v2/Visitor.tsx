/** Ce que voit un visiteur sans compte : questions restantes, invitation à se connecter. */
import { LogIn, ShieldAlert } from "lucide-react";
import { accountUrl, useAuthStore } from "@/stores/authStore";
import { count } from "./text";
import { Ic } from "./ui";

/** Les deux liens vers les pages de compte, qui ramènent ensuite ici. */
export function AccountLinks() {
  return (
    <div className="row" style={{ flexWrap: "wrap" }}>
      <a className="btn pri" href={accountUrl("login")}><Ic icon={LogIn} />Se connecter</a>
      <a className="btn sec" href={accountUrl("signup")}>Créer un compte</a>
    </div>
  );
}

/** Une page réservée aux comptes. */
export function MembersOnly({ title, text }: { title: string; text: string }) {
  return (
    <main className="main">
      <div className="scroll">
        <div className="page-col">
          <h1 className="ph1">{title}</h1>
          <p className="t2" style={{ margin: "4px 0 24px", maxWidth: 560 }}>{text}</p>
          <AccountLinks />
        </div>
      </div>
    </main>
  );
}

/** Une adresse qui ne mène nulle part : espace supprimé, ou accès retiré. */
export function MissingSpace({ onHome }: { onHome: () => void }) {
  return (
    <main className="main">
      <div className="scroll">
        <div className="page-col">
          <h1 className="ph1">Espace introuvable</h1>
          <p className="t2" style={{ margin: "4px 0 24px" }}>Il a été supprimé, ou votre compte n'y a pas accès.</p>
          <button className="btn sec" onClick={onHome}>Voir mes espaces</button>
        </div>
      </div>
    </main>
  );
}

/** Questions qui restent à un visiteur ; null pour un compte. */
export const useQuestionsLeft = () => useAuthStore((s) => (s.user?.guest ? s.user.guest_left ?? 0 : null));

export function QuestionsLeft({ left }: { left: number }) {
  return (
    <span>
      Sans compte : encore {count(left, "question")}. <a className="lnk" href={accountUrl("login")}>Se connecter</a>
    </span>
  );
}

/** Prend la place de la zone de question quand les 3 questions sont utilisées. */
export function NoQuestionsLeft() {
  return (
    <div className="composer limit" role="status">
      <p>Vous avez utilisé vos 3 questions sans compte. Connectez-vous pour continuer.</p>
      <AccountLinks />
    </div>
  );
}

/** Rappel discret sous la zone de question. */
export function HealthNotice() {
  return (
    <p className="health">
      <Ic icon={ShieldAlert} />
      <span>
        Assistant documentaire, ne remplace pas le jugement clinique. N'entrez aucune donnée de patient : les questions sont envoyées à un service externe.
      </span>
    </p>
  );
}
