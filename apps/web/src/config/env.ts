// A fixture build is optimized (PROD) but must still use fixture data (MODE).
// Node's test runner does not inject a Vite environment.
export const productionData = import.meta.env?.MODE === "production";
export const europePreview = import.meta.env?.MODE === "europe";
export const productionBuild = import.meta.env?.PROD === true;
export const dataBaseUrl = import.meta.env?.VITE_DATA_BASE_URL;
