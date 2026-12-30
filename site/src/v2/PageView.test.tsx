// @vitest-environment jsdom
/** La page source : image d'abord, zoom, changement de page, texte lu. */
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { api } from "@/lib/api";
import { PageView } from "./PageView";
import type { Evidence } from "./types";

vi.mock("@/lib/api", () => ({ BASE_URL: "/api/v1", api: { get: vi.fn() } }));
const get = vi.mocked(api.get);
const quote = "une pression entre 130 et 139 mmHg";
const ev = { source: "S001", document_id: 7, page_no: 3, heading: "", quote, mark: [quote.indexOf("139"), quote.indexOf("139") + 3], table: null, found: "139" } as unknown as Evidence;

beforeEach(() => {
  get.mockImplementation(async (path: string) => {
    const page = Number(path.split("/").pop());
    return { document_id: 7, page, pages: 4, text: `Page ${page} : ${quote}.`, visual_text: "", summary: "", read: page !== 4 } as never;
  });
});
afterEach(cleanup);

const image = () => screen.getByRole("img") as HTMLImageElement;

it("montre l'image de la page citée, l'extrait et le texte lu", async () => {
  render(<QueryClientProvider client={new QueryClient()}><PageView docId={7} page={3} ev={ev} /></QueryClientProvider>);
  expect(image().getAttribute("src")).toBe("/api/v1/documents/7/pages/3/image");
  expect(screen.getByText("Extrait cité")).toBeTruthy();
  expect(await screen.findByText("Texte lu")).toBeTruthy();
  expect([...document.querySelectorAll("mark")].map((m) => m.textContent)).toContain("139");

  await userEvent.click(screen.getByRole("button", { name: "Agrandir" }));
  expect(image().style.width).toBe("150%");
  await userEvent.click(screen.getByRole("button", { name: "Page suivante" }));
  expect(image().getAttribute("src")).toBe("/api/v1/documents/7/pages/4/image");
  expect(screen.queryByText("Extrait cité")).toBeNull(); // l'extrait appartient à la page 3
  expect(await screen.findByText(/n'a pas encore lu cette page/)).toBeTruthy();
  expect((screen.getByRole("button", { name: "Page suivante" }) as HTMLButtonElement).disabled).toBe(true);
});

it("va à la page tapée, et refuse un numéro hors du document", async () => {
  render(<QueryClientProvider client={new QueryClient()}><PageView docId={7} page={3} /></QueryClientProvider>);
  await screen.findByText("Texte lu");
  const field = screen.getByRole("textbox", { name: "Numéro de page" }) as HTMLInputElement;
  await userEvent.clear(field);
  await userEvent.type(field, "9{Enter}");
  expect(field.value).toBe("3");
  await userEvent.clear(field);
  await userEvent.type(field, "1{Enter}");
  expect(image().getAttribute("src")).toBe("/api/v1/documents/7/pages/1/image");
});

it("dit quand l'image manque", () => {
  render(<QueryClientProvider client={new QueryClient()}><PageView docId={7} page={3} /></QueryClientProvider>);
  fireEvent.error(image());
  expect(screen.getByText("L'image de cette page n'est pas disponible.")).toBeTruthy();
});
