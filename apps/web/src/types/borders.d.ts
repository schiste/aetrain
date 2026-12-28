declare module "*.geojson?packed" {
  const countries: import("../data/border-codec.ts").PackedCountry[];
  export default countries;
}
