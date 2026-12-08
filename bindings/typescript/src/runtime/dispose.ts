// `Symbol.dispose` and `Symbol.asyncDispose`, where the engine lacks them, as
// Hermes and ArkTS do: the registered symbols that TypeScript's and Babel's
// lowering of `using` declarations fall back to. An entry imports it before
// the package's classes, which name the symbols as they are defined.

const symbols = Symbol as { dispose?: symbol; asyncDispose?: symbol };
symbols.dispose ??= Symbol.for("Symbol.dispose");
symbols.asyncDispose ??= Symbol.for("Symbol.asyncDispose");
