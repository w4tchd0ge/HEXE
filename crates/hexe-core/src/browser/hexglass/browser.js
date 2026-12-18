// The one alias module (docs/design/hexglass.md D7): every other file reaches the
// extension API through `api`, so a Firefox build (appendix A) changes only this line.

export const api = globalThis.browser ?? globalThis.chrome;
