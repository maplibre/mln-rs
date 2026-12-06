// The native module as ArkTS imports it, by its library's name: the exports
// that its registration defined (src/runtime/native.ts says what they are).

declare module "libmln_js.so" {
  const module: unknown;
  export default module;
}
