// vibeops.config.mjs — what is true of THIS repository, for every caller of the gate.
//
// Written by hand, and committed. It is the `declared` layer; `vibeops.config.json` beside it is the
// `managed` one, written by `vibe-ops harness sync`, and the two are read together.
//
// `.mjs` because this repository has no package.json to declare a module type: it is a Rust crate.

export default {
  // This repository's own detectors. A local ops is composed by the CLI itself, so a bare
  // `vibe-ops check` runs it too; a gate nothing names here never runs, and the run stays green while
  // saying nothing.
  ops: {
    "explosive-sandbox": "./.vibe-ops/ops.json",
  },

  settings: {
    // The config cascade runs from this repository up to the home directory, so a parent directory may
    // switch exposure checks off for reasons true of itself and false here. This repository is meant to
    // be published, so no machine path may land in it: an empty ledger in this nearer layer wins the key
    // and keeps every exposure check armed.
    exposure: { disabled: {} },
  },
};
