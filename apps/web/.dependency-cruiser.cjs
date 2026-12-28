module.exports = {
  forbidden: [
    { name: "no-circular", severity: "error", from: {}, to: { circular: true } },
    {
      name: "no-views-in-core",
      severity: "error",
      from: { path: "^src/(data|state|engine|types|lib|journey/interest|map/landmass-model)\\b" },
      to: { path: "^src/(ui|workers)/" }
    },
    {
      name: "no-implementation-dependencies-in-ui-runtime",
      severity: "error",
      from: { path: "^src/ui/runtime/" },
      to: {
        path: "^src/(engine/|workers/|state/|ui/(components|shell)/|data/runtime-data\\.)",
        dependencyTypesNot: ["type-only"]
      }
    },
    {
      name: "no-feature-internals",
      severity: "error",
      from: { path: "^src/", pathNot: "^src/(journey/|workers/journey\\.worker\\.ts$)" },
      to: { path: "^src/journey/(?!(?:panel|interest|starters)\\.ts$|launch\\.css$)" }
    }
  ],
  options: {
    includeOnly: "^src/",
    exclude: "\\.test\\.ts$",
    tsPreCompilationDeps: true,
    doNotFollow: { path: "node_modules" }
  }
};
