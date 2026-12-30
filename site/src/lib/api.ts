import { goToLogin, useAuthStore } from "@/stores/authStore";

export const BASE_URL = "/api/v1";

/** Réponse refusée par le serveur, avec son code HTTP. */
export class ApiError extends Error {
  status: number;
  /** Le champ `detail` quand il est structuré (une liste de problèmes, par exemple). */
  data?: unknown;
  constructor(message: string, status: number, data?: unknown) {
    super(message);
    this.status = status;
    this.data = data;
  }
}

/**
 * Transforme un refus en ApiError. Un 401 mène à la page de connexion quand la
 * personne a demandé une action (`action`) ou que sa session a expiré ; une
 * lecture refusée à un visiteur, ou sa limite de questions, reste sur la page.
 */
export async function toApiError(response: Response, fallback = "Une erreur est survenue.", action = false): Promise<ApiError> {
  const body = await response.json().catch(() => ({ detail: fallback }));
  const structured = body.detail && typeof body.detail === "object" ? body.detail : undefined;
  const detail = typeof body.detail === "string" ? body.detail
    : typeof structured?.message === "string" ? structured.message : fallback;
  const user = useAuthStore.getState().user;
  if (response.status === 401 && structured?.code !== "guest_limit" && (action || (user && !user.guest))) goToLogin();
  return new ApiError(detail, response.status, structured);
}

const OFFLINE = "Le site ne répond pas. Vérifiez votre connexion, puis réessayez.";

/** fetch, avec une phrase lisible quand le site est injoignable. */
export async function send(path: string, options?: RequestInit): Promise<Response> {
  try {
    return await fetch(`${BASE_URL}${path}`, options);
  } catch (e) {
    if ((e as Error).name === "AbortError") throw e;
    throw new Error(OFFLINE);
  }
}

class ApiClient {
  private async request<T>(path: string, options?: RequestInit): Promise<T> {
    const response = await send(path, { ...options, headers: { "Content-Type": "application/json", ...options?.headers } });

    if (!response.ok) {
      throw await toApiError(response, undefined, options?.method !== "GET");
    }

    if (response.status === 204) {
      return undefined as T;
    }

    return response.json();
  }

  get<T>(path: string) {
    return this.request<T>(path, { method: "GET" });
  }

  /** Une réponse en texte ou en Markdown. */
  async getText(path: string): Promise<string> {
    const response = await send(path);
    if (!response.ok) {
      throw await toApiError(response);
    }
    return response.text();
  }

  post<T>(path: string, data?: unknown) {
    return this.request<T>(path, {
      method: "POST",
      body: data ? JSON.stringify(data) : undefined,
    });
  }

  put<T>(path: string, data?: unknown) {
    return this.request<T>(path, {
      method: "PUT",
      body: data ? JSON.stringify(data) : undefined,
    });
  }

  patch<T>(path: string, data: unknown) {
    return this.request<T>(path, {
      method: "PATCH",
      body: JSON.stringify(data),
    });
  }

  delete(path: string) {
    return this.request(path, { method: "DELETE" });
  }

  async downloadFile(path: string, filename: string): Promise<void> {
    const response = await send(path);

    if (!response.ok) {
      throw await toApiError(response, "Le téléchargement a échoué.", true);
    }

    const blob = await response.blob();
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = filename;
    document.body.appendChild(a);
    a.click();
    document.body.removeChild(a);
    URL.revokeObjectURL(url);
  }

  async uploadFile<T>(path: string, file: File): Promise<T> {
    const formData = new FormData();
    formData.append("file", file);

    const response = await send(path, { method: "POST", body: formData });

    if (!response.ok) {
      throw await toApiError(response, "L'envoi du fichier a échoué.", true);
    }

    return response.json();
  }
}

export const api = new ApiClient();
