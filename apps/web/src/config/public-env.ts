// Run at Vite startup, before public values can enter HTML or JS. The public
// data root is a directory, never a credential-bearing or signed endpoint.
export function validatePublicEnv(env: Record<string, unknown>): void {
  for (const key of Object.keys(env)) {
    if (key.startsWith("VITE_") && key !== "VITE_DATA_BASE_URL") {
      throw new Error("Unapproved VITE_ variable in browser configuration");
    }
  }
  const raw = env.VITE_DATA_BASE_URL;
  const invalid = () => new Error("VITE_DATA_BASE_URL must be a public HTTP(S) or root-relative directory URL");
  if (typeof raw !== "string" || !raw || /[\s\\?#]/.test(raw)) throw invalid();
  const relative = raw.startsWith("/") && !raw.startsWith("//");
  if (!relative && !/^https?:\/\//i.test(raw)) throw invalid();
  const url = URL.parse(raw, "https://example.invalid/");
  if (!url || url.username || url.password) throw invalid();
}
