const profilePattern = /^[A-Za-z0-9_-]{43}$/u;
const localPreference = "quanta-pages-device-only";

export function pagesIdentity(editorOrigin: string | undefined, authOrigin: string | undefined) {
  if (!editorOrigin || editorOrigin !== window.location.origin || !authOrigin) return null;
  const auth = new URL(authOrigin);
  if (auth.origin !== authOrigin || auth.protocol !== "https:" || authOrigin === editorOrigin)
    return null;

  function setDeviceOnly(deviceOnly: boolean) {
    try {
      if (deviceOnly) sessionStorage.setItem(localPreference, "1");
      else sessionStorage.removeItem(localPreference);
    } catch {
      // The browser can still use device storage if session storage is unavailable.
    }
  }

  async function profile() {
    try {
      if (sessionStorage.getItem(localPreference)) return null;
      const response = await fetch(`${authOrigin}/pages/auth/session`, {
        credentials: "include",
        cache: "no-store",
        redirect: "error",
        signal: AbortSignal.timeout(2500),
      });
      if (!response.ok) return null;
      const session: { profile?: unknown } = await response.json();
      return typeof session.profile === "string" && profilePattern.test(session.profile)
        ? session.profile
        : null;
    } catch {
      return null;
    }
  }

  return {
    profile,
    signIn: `${authOrigin}/pages/auth/start`,
    prepareSignIn: () => setDeviceOnly(false),
    async signOut() {
      setDeviceOnly(true);
      try {
        const response = await fetch(`${authOrigin}/pages/auth/logout`, {
          method: "POST",
          credentials: "include",
          cache: "no-store",
          redirect: "error",
          signal: AbortSignal.timeout(2500),
        });
        return response.status === 204;
      } catch {
        return false;
      }
    },
  };
}

export function workspaceStorage(
  profile: string | null,
  storage: IDBFactory | undefined = globalThis.indexedDB,
) {
  if (!profile || !storage) return storage;
  if (!profilePattern.test(profile)) throw new TypeError("Invalid Quanta local workspace profile");
  return {
    open(name: string, version?: number) {
      return storage.open(`${name}-profile-${profile}`, version);
    },
  };
}
