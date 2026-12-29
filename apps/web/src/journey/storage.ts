import { createDiagnostics, summarizeError } from "../app-shell/diagnostics.ts";
import { parseSaved, type Saved } from "./saved.ts";

const storageName = "aetrain.journey.v1";
const diagnostics = createDiagnostics("web/journey/storage");
type Store = Pick<Storage, "getItem" | "setItem">;

function empty(): Saved {
  return { saved: [], rides: {}, quotes: {}, pass: "", currency: "EUR" };
}

export function createJourneyStorage(storage: () => Store) {
  // Retain one session-only draft after a failed write, never a successful
  // read. Removal or replacement of the backing record invalidates the draft.
  let draft: { base: string | null | undefined; data: Saved } | undefined;
  function read() {
    try {
      return storage().getItem(storageName);
    } catch (error) {
      diagnostics.warn("Saved journey unavailable", { error: summarizeError(error) });
      return undefined;
    }
  }

  return function open() {
    let base = read();
    if (draft && draft.base !== base) draft = undefined;
    const parsed = base == null ? undefined : parseSaved(base);
    // Protect newer or unreadable records from destructive downgrades.
    const unavailable = base !== null && !parsed;
    const data = draft?.data ?? parsed ?? empty();
    function save() {
      if (base !== read()) return "changed";
      if (!unavailable) {
        try {
          const next = JSON.stringify({ ...data, schemaVersion: 1 });
          storage().setItem(storageName, next);
          base = next;
          draft = undefined;
          return "saved";
        } catch (error) {
          diagnostics.warn("Journey saved in memory only", { error: summarizeError(error) });
        }
      }
      draft = { base, data };
      return "session";
    }
    return { data, save, unavailable };
  };
}
