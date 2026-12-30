// @vitest-environment jsdom
/** Consommation dans la conversation : la ligne sous une réponse, puis
 *  l'avertissement quand les appels gratuits du jour sont presque ou tous
 *  utilisés. Aucun prix : les modèles sont gratuits. */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { api } from "@/lib/api";
import { BudgetBanner, useBudgetBanner } from "./Budget";
import { UsageLine } from "./Answer";
import { budgetBanner, dayLevel, dayText, fmtTokens, plural, resetTime, shortModel, usageLine, type DayCalls } from "./usage";
import type { Budget, Usage, V2Message } from "./types";

vi.mock("@/lib/api", async () => {
  const real = await vi.importActual<typeof import("@/lib/api")>("@/lib/api");
  return { ApiError: real.ApiError, api: { get: vi.fn(), post: vi.fn(), patch: vi.fn(), delete: vi.fn() } };
});
const get = api.get as unknown as ReturnType<typeof vi.fn>;

const usage = (over: Partial<Usage> = {}): Usage => ({
  model: "google/gemma-4-31b-it:free", provider: "openrouter", billing: "local", input_tokens: 12_000, output_tokens: 820,
  cache_read_tokens: 400, cache_write_tokens: 0, latency_ms: 20_000, estimated_cost_usd: null, ...over,
});

const NOW = new Date("2026-12-28T10:00:00Z");
const budget = (over: Partial<Budget & DayCalls> = {}): Budget & DayCalls => ({
  model: { provider: "openrouter", model: "google/gemma-4-31b-it:free", billing: "local", price: null },
  limits: [], blocked: false, resets_at: "2026-12-29T00:00:00Z", unpriced_requests: 0,
  thresholds: { notice: 0.5, warn: 0.8 }, calls_today: 42, calls_limit: 50, ...over,
});

afterEach(cleanup);
beforeEach(() => {
  get.mockReset();
  localStorage.clear();
});

describe("formatting", () => {
  it.each([
    ["google/gemma-4-31b-it:free", "gemma-4-31b-it"], ["gemma3:12b", "gemma3:12b"], ["demo", "demo"], [null, "Modèle"],
  ])("shortModel(%s) = %s", (m, out) => expect(shortModel(m)).toBe(out));

  it.each([[0, "0"], [820, "820"], [1000, "1\u00a0k"], [12_400, "12,4\u00a0k"], [12_449, "12,4\u00a0k"], [149_999, "150\u00a0k"],
    [1_250_000, "1,25\u00a0M"]])("fmtTokens(%d) = %s", (n, out) => expect(fmtTokens(n)).toBe(out));

  it.each([[0, "0 appel"], [1, "1 appel"], [2, "2 appels"]])("plural(%d) = %s", (n, out) => expect(plural(n, "appel")).toBe(out));

  it("writes a date inside a sentence, reading a date without zone as UTC", () => {
    const now = new Date(2026, 11, 28, 18, 0);
    expect(dayText(new Date(2026, 11, 28, 16, 36).toISOString(), now)).toBe("à 16:36");
    expect(dayText(new Date(2026, 11, 27, 9, 0).toISOString(), now)).toBe("hier");
    expect(dayText(new Date(2026, 11, 3, 12, 0).toISOString(), now)).toBe("le 3 déc.");
    expect(dayText(new Date(2025, 11, 3, 12, 0).toISOString(), now)).toBe("le 3 déc. 2025");
    expect(dayText("2026-12-28T16:36:00", now)).toBe(dayText("2026-12-28T16:36:00Z", now));
  });
});

describe("usage line", () => {
  it("model, tokens, speed and time, never a price", () => {
    const l = usageLine(usage())!;
    expect(l.text).toBe("gemma-4-31b-it · 13,2\u00a0k jetons · ≈41 jetons/s · 20 s · gratuit");
    expect(l.title).toMatch(/12\s400 jetons lus/);
    expect(l.title).toContain("820 jetons écrits");
    expect(l.text + l.title).not.toContain("$");
  });

  it("a slow speed keeps one decimal", () => {
    expect(usageLine(usage({ output_tokens: 21, latency_ms: 36_000 }))!.text).toContain("≈0,6 jetons/s");
  });

  it("without timing leaves the speed and the time out", () => {
    expect(usageLine(usage({ latency_ms: 0 }))!.text).toBe("gemma-4-31b-it · 13,2\u00a0k jetons · gratuit");
  });

  it("without tokens shows the model and the time only", () => {
    const l = usageLine(usage({ input_tokens: 0, output_tokens: 0, cache_read_tokens: 0, latency_ms: 4_200 }))!;
    expect(l.text).toBe("gemma-4-31b-it · 4,2 s · gratuit");
    expect(l.title).not.toContain("jetons");
  });

  it("nothing to show for old answers or empty usage", () => {
    expect(usageLine(null)).toBeNull();
    expect(usageLine(undefined)).toBeNull();
    expect(usageLine(usage({ input_tokens: 0, output_tokens: 0, cache_read_tokens: 0, latency_ms: 0 }))).toBeNull();
  });

  it("renders under the answer with the details as a tooltip", () => {
    const msg = { key: "m", role: "assistant", content: "x", sources: [], images: [], provenance: null, steps: [],
      usage: usage() } as V2Message;
    render(<UsageLine msg={msg} />);
    const el = screen.getByText(/^gemma-4-31b-it · 13,2/);
    expect(el.getAttribute("title")).toContain("820 jetons écrits");
  });
});

describe("daily limit", () => {
  it.each([[0, "ok"], [39, "ok"], [40, "warn"], [49, "warn"], [50, "exceeded"], [53, "exceeded"]])(
    "%d calls out of 50 is %s", (n, level) => expect(dayLevel({ calls_today: n, calls_limit: 50 })).toBe(level));

  it("nothing without a count or a limit, or far from the limit", () => {
    expect(budgetBanner(undefined)).toBeNull();
    expect(budgetBanner(budget({ calls_today: null }))).toBeNull();
    expect(budgetBanner(budget({ calls_limit: 0 }))).toBeNull();
    expect(budgetBanner(budget({ calls_today: 12 }))).toBeNull();
  });

  it("nearly used: how many and when it starts again", () => {
    const b = budgetBanner(budget(), null, NOW)!;
    expect(b.level).toBe("warn");
    expect(b.text).toBe(`42 appels gratuits utilisés sur 50 aujourd'hui. Le compteur repart à zéro à ${resetTime(NOW)}.`);
    expect(b.dismissible).toBe(true);
  });

  it("used up and refused by the server: paused, cannot be hidden", () => {
    const b = budgetBanner(budget({ calls_today: 50, blocked: true }), "exceeded:2026-12-28", NOW)!;
    expect(b.blocked).toBe(true);
    expect(b.dismissible).toBe(false);
    expect(b.text).toBe(`Les 50 appels gratuits du jour sont utilisés. Vous pourrez poser de nouvelles questions à partir de ${resetTime(NOW)}.`);
  });

  it("used up but not refused: questions still go through, with a warning", () => {
    const b = budgetBanner(budget({ calls_today: 51 }), null, NOW)!;
    expect(b.blocked).toBe(false);
    expect(b.text).toContain(`Les réponses peuvent échouer jusqu'à ${resetTime(NOW)}.`);
  });

  it("hidden stays hidden at that level, and comes back at the next one or the next day", () => {
    const warn = budgetBanner(budget(), null, NOW)!;
    expect(budgetBanner(budget(), warn.dismissKey, NOW)).toBeNull();
    expect(budgetBanner(budget({ calls_today: 50 }), warn.dismissKey, NOW)).not.toBeNull();
    expect(budgetBanner(budget(), warn.dismissKey, new Date("2026-12-29T10:00:00Z"))).not.toBeNull();
  });
});

function Harness({ ws }: { ws: number }) {
  const [banner, dismiss] = useBudgetBanner(ws);
  return (
    <>
      <BudgetBanner banner={banner} onDismiss={dismiss} />
      <span data-testid="paused">{String(!!banner?.blocked)}</span>
    </>
  );
}

function mount(ws = 3) {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(<QueryClientProvider client={qc}><Harness ws={ws} /></QueryClientProvider>);
}

describe("limit notice on screen", () => {
  it("asks the workspace and can be hidden until it changes", async () => {
    get.mockResolvedValue(budget());
    mount();
    expect((await screen.findByRole("status")).textContent).toContain("42 appels gratuits utilisés sur 50");
    expect(get).toHaveBeenCalledWith("/workspaces/3/budget");
    await userEvent.click(screen.getByRole("button", { name: "Masquer l'avertissement" }));
    expect(screen.queryByRole("status")).toBeNull();
    cleanup();
    mount();  // stays hidden after a reload
    await waitFor(() => expect(get).toHaveBeenCalledTimes(2));
    expect(screen.queryByRole("status")).toBeNull();
    cleanup();
    mount(4);  // another workspace is not affected
    expect(await screen.findByRole("status")).toBeTruthy();
  });

  it("a used-up limit pauses the composer with an alert that cannot be hidden", async () => {
    get.mockResolvedValue(budget({ blocked: true, calls_today: 50 }));
    mount();
    expect((await screen.findByRole("alert")).textContent).toContain("Vous pourrez poser de nouvelles questions");
    expect(screen.getByTestId("paused").textContent).toBe("true");
    expect(screen.queryByRole("button", { name: "Masquer l'avertissement" })).toBeNull();
  });

  it("shows nothing far from the limit", async () => {
    get.mockResolvedValue(budget({ calls_today: 3 }));
    mount();
    await waitFor(() => expect(get).toHaveBeenCalled());
    expect(screen.queryByRole("status")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByTestId("paused").textContent).toBe("false");
  });

  it("a failed budget request shows nothing (never blocks the chat)", async () => {
    get.mockRejectedValue(new Error("down"));
    mount();
    await waitFor(() => expect(get).toHaveBeenCalled());
    expect(screen.queryByRole("status")).toBeNull();
    expect(screen.getByTestId("paused").textContent).toBe("false");
  });
});
