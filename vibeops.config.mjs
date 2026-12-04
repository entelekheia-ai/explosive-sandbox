// vibeops.config.mjs — what is true of THIS repository, for every caller of the gate.
//
// Written by hand, and committed. It is the `declared` layer; `vibeops.config.json` beside it is the
// `managed` one, written by `vibe-ops harness sync`, and the two are read together.
//
// `.mjs` because this repository has no package.json to declare a module type: it is a Rust crate.

export default {
  settings: {
    // The config cascade runs from this repository up to the home directory, so a parent directory may
    // switch exposure checks off for reasons true of itself and false here. This repository is meant to
    // be published, so no machine path may land in it: an empty ledger in this nearer layer wins the key
    // and keeps every exposure check armed.
    exposure: { disabled: {} },
    // `commands/setup.md` runs `${CLAUDE_PLUGIN_ROOT}/bin/explosive-sandbox` and `bin/launchers`, which
    // `scripts/package-plugin.sh` builds into the released plugin tree and which are never committed, so
    // the existence check cannot pass in the repository; its line-level `allow` only covers a path that
    // climbs out of the root.
    check: {
      disabled: {
        "plugin-root-paths":
          "the plugin's bin/ is built by scripts/package-plugin.sh at release and never committed",
      },
    },
  },
};
