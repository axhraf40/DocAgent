/** Ce que la personne a choisi pour ses questions : le modèle et les documents où chercher. */
import { create } from "zustand";

const MODEL_KEY = "docagent_model";
const NONE: number[] = [];

interface Choices {
  /** "" : automatique */
  model: string;
  /** documents choisis par espace ; aucun : tous */
  documents: Record<number, number[]>;
  setModel: (id: string) => void;
  setDocuments: (ws: number, ids: number[]) => void;
}

export const useChoices = create<Choices>((set) => ({
  model: localStorage.getItem(MODEL_KEY) ?? "",
  documents: {},
  setModel: (model) => (localStorage.setItem(MODEL_KEY, model), set({ model })),
  setDocuments: (ws, ids) => set((s) => ({ documents: { ...s.documents, [ws]: ids } })),
}));

export const useChosenDocuments = (ws: number) => useChoices((s) => s.documents[ws] ?? NONE);
