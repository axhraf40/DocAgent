import { useCallback, useEffect, useState } from "react";
import { BrowserRouter, Navigate, Route, Routes } from "react-router-dom";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { Toaster } from "sonner";
import { api } from "@/lib/api";
import { type AuthConfig, type AuthUser, useAuthStore } from "@/stores/authStore";
import { useThemeStore } from "@/stores/useThemeStore";
import { V2Shell } from "@/v2/V2App";

const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      refetchOnWindowFocus: false,
      retry: 1,
    },
  },
});

/** Demande qui utilise le site avant d'afficher une page : un compte ou un visiteur. */
function Session({ children }: { children: React.ReactNode }) {
  const user = useAuthStore((s) => s.user);
  const [failed, setFailed] = useState("");
  const load = useCallback(async () => {
    setFailed("");
    try {
      const [config, me] = await Promise.all([api.get<AuthConfig>("/auth/config"), api.get<AuthUser>("/auth/me")]);
      useAuthStore.getState().setConfig(config);
      useAuthStore.getState().setUser(me);
    } catch (e) {
      setFailed((e as Error).message);
    }
  }, []);
  useEffect(() => void load(), [load]);
  if (user) return children;
  return (
    <div className="v2" data-theme={document.documentElement.dataset.theme}>
      <div className="gate" role="status">
        {failed ? (
          <>
            <p>{failed}</p>
            <button className="btn sec" onClick={load}>Réessayer</button>
          </>
        ) : (
          <span className="t3">Chargement…</span>
        )}
      </div>
    </div>
  );
}

function AppRoutes() {
  return (
    <Routes>
      <Route path="/" element={<V2Shell />} />
      <Route path="/w/:ws" element={<V2Shell />} />
      <Route path="/w/:ws/c/:chatId" element={<V2Shell />} />
      <Route path="/w/:ws/documents" element={<V2Shell />} />
      <Route path="/w/:ws/compare" element={<V2Shell />} />
      <Route path="/w/:ws/prompts" element={<V2Shell />} />
      <Route path="/w/:ws/skills" element={<V2Shell />} />
      <Route path="/w/:ws/tools" element={<V2Shell />} />
      <Route path="/w/:ws/marketplace" element={<V2Shell />} />
      <Route path="/w/:ws/settings" element={<V2Shell />} />
      <Route path="*" element={<Navigate to="/" replace />} />
    </Routes>
  );
}

function App() {
  const theme = useThemeStore((s) => s.theme);
  return (
    <QueryClientProvider client={queryClient}>
      <Session>
        <BrowserRouter>
          <AppRoutes />
        </BrowserRouter>
      </Session>
      <Toaster
        theme={theme}
        position="bottom-right"
        richColors
        toastOptions={{ duration: 4000, className: "text-sm", closeButtonAriaLabel: "Fermer" }}
        containerAriaLabel="Notifications"
      />
    </QueryClientProvider>
  );
}

export default App;
