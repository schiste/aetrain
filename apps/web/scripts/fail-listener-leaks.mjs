process.on("warning", warning => {
  if (warning.name === "MaxListenersExceededWarning") throw warning;
});
