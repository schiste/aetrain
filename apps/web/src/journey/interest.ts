// Compact build-time evidence. No network request per city and no dependency on rail degree.
export type Evidence = [
  qid: number,
  links: number,
  count: number,
  themes: number,
  strongest: number,
  close: number
];
export type InterestIndex = Record<string, Evidence>;

export function cityInterest([, links, count, themes, strongest, close]: Evidence) {
  const coverage = Number(links > 0) + Number(links >= 25) + Number(links >= 75);
  const choice = Number(count > 0) + Number(count >= 5) + Number(count >= 20);
  const variety = Number(themes >= 2) + Number(themes >= 4);
  const landmark = Number(strongest >= 20);
  const proximity = Number(close > 0);
  return {
    coverage,
    choice,
    variety,
    landmark,
    proximity,
    total: coverage + choice + variety + landmark + proximity
  };
}

export function isEvidence(value: unknown): value is Evidence {
  return Array.isArray(value) && value.length === 6 && value.every(Number.isFinite);
}
