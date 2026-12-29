export function formatMinutes(minutes: number | null | undefined): string {
  if (minutes !== 0 && !minutes) {
    return "—";
  }

  const hours = Math.floor(minutes / 60);
  const remainder = minutes % 60;

  if (hours > 0) {
    return remainder > 0 ? `${hours}h${String(remainder).padStart(2, "0")}` : `${hours}h`;
  }

  return `${remainder}min`;
}
