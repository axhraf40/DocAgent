/** Avertissement sur la limite gratuite du jour, au-dessus de la zone de question. */
import { useState } from "react";
import { AlertTriangle, X } from "lucide-react";
import { useBudget } from "./data";
import { Ic } from "./ui";
import { budgetBanner, type Banner } from "./usage";

const dismissedKey = (ws: number) => `docagent_limite_masquee_${ws}`;

/** L'avertissement d'un espace, ou null ; dit aussi à la zone de question si elle est en pause. */
export function useBudgetBanner(ws: number): [Banner | null, () => void] {
  const budget = useBudget(ws);
  const [, rerender] = useState(0);
  const banner = budgetBanner(budget.data, localStorage.getItem(dismissedKey(ws)));
  const dismiss = () => {
    if (!banner) return;
    localStorage.setItem(dismissedKey(ws), banner.dismissKey);
    rerender((n) => n + 1);
  };
  return [banner, dismiss];
}

export function BudgetBanner({ banner, onDismiss }: { banner: Banner | null; onDismiss: () => void }) {
  if (!banner) return null;
  return (
    <div className={`budget ${banner.level}`} role={banner.blocked ? "alert" : "status"} aria-live="polite">
      <Ic icon={AlertTriangle} className="bi" />
      <span>{banner.text}</span>
      {banner.dismissible && (
        <button className="ib x" title="Masquer jusqu'au prochain changement" aria-label="Masquer l'avertissement" onClick={onDismiss}>
          <Ic icon={X} />
        </button>
      )}
    </div>
  );
}
