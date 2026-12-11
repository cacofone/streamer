// The lint of the scripts in assets/js (run it with `mise run lint-js`). The files are not modules: build.rs joins them
// into one script, so they share one scope, and a function of one file is called from another. So that the lint knows
// that, this file reads the top level of every file, and what it declares is a global of all the others. A name that
// two files declare stops the lint: in the joined script the second would silently replace the first.
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import js from "@eslint/js";
import globals from "globals";

const root = new URL("./assets/js", import.meta.url).pathname;

function files(dir) {
  return readdirSync(dir, { withFileTypes: true }).flatMap((entry) =>
    entry.isDirectory() ? files(join(dir, entry.name)) : entry.name.endsWith(".js") ? [join(dir, entry.name)] : [],
  );
}

const declared = new Map(); // name -> the file that declares it
const shared = {};
for (const file of files(root)) {
  for (const line of readFileSync(file, "utf8").split("\n")) {
    const match = /^(?:async\s+)?(?:function|const|let|var)\s+([A-Za-z_$][\w$]*)/.exec(line);
    if (!match) continue;
    const name = match[1];
    if (declared.has(name)) {
      throw new Error(`${name} is declared in ${declared.get(name)} and in ${file}: the joined script has one scope`);
    }
    declared.set(name, file);
    shared[name] = "writable";
  }
}

export default [
  js.configs.recommended,
  {
    files: ["assets/js/**/*.js"],
    languageOptions: {
      ecmaVersion: 2023,
      sourceType: "script",
      globals: { ...globals.browser, ...shared },
    },
    rules: {
      // a name of the top level is declared in one file and used in others: it is not unused, and the declaration is not
      // a redeclaration of the global that this file made for the others
      "no-unused-vars": ["error", { vars: "local", args: "after-used" }],
      "no-redeclare": ["error", { builtinGlobals: false }],
      "no-implicit-globals": "off",
      // `x == null` is the check for null and undefined, and is kept; every other comparison is strict
      eqeqeq: ["error", "always", { null: "ignore" }],
      "prefer-const": "error",
      "no-var": "error",
    },
  },
  {
    // the state is declared here and changed by the other files, which the lint does not see: it is not constant
    files: ["assets/js/state.js"],
    rules: { "prefer-const": "off" },
  },
];
