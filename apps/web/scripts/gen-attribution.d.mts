export interface GeneratedSource {
  id: string;
  provider: string;
  licence: string;
  spdx: string | null;
  licenceUrl: string;
  sourceUrl: string;
}
export function buildAttribution(manifestDir?: string): GeneratedSource[];
export function renderSourcesModule(sources: GeneratedSource[]): string;
