// A fixture build is optimized (PROD) but must still use fixture data (MODE).
// Node's test runner does not inject a Vite environment.
const hasEnv = typeof import.meta.env !== "undefined";
export const productionData = hasEnv && import.meta.env.MODE === "production";
export const europePreview = hasEnv && import.meta.env.MODE === "europe";
export const productionBuild = hasEnv && import.meta.env.PROD === true;
export const dataBaseUrl = hasEnv ? import.meta.env.VITE_DATA_BASE_URL : undefined;
