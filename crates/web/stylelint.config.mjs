// The lint of the style sheets in assets/css (run it with `mise run lint-css`). It follows the standard rules, with the
// changes that this page needs: its own names (see docs/web-rename-map.md), the dense one-rule-per-line style of the
// sheets, and a few rules that the split of the sheets by component makes noisy.
export default {
  extends: ["stylelint-config-standard"],
  plugins: ["stylelint-plugin-use-baseline"],
  rules: {
    // the features of CSS that a browser has had for less than 30 months are fine; only what is not in every browser warns
    // user-select and overscroll-behavior are not in every browser without a prefix or a limit (Safari)
    "plugin/use-baseline": [true, { available: "newly", ignoreProperties: { "user-select": ["/^.+$/"], "overscroll-behavior": ["/^.+$/"] } }],

    // the names: part_ module_ deck_ frame_ util_ and then snake_case, __ for a piece of a component, is_ and as_ for a
    // state and a variant
    "selector-class-pattern": [
      "^((part|module|deck|frame|util)_[a-z0-9]+(_[a-z0-9]+)*(__[a-z0-9]+(_[a-z0-9]+)*)?|(is|as)_[a-z0-9]+(_[a-z0-9]+)*)$",
      { message: (name) => `Expected class "${name}" to be part_, module_, deck_, frame_ or util_ (snake_case), or is_ or as_` },
    ],
    "selector-id-pattern": [
      "^[a-z0-9]+(_[a-z0-9]+)*(__[a-z0-9]+(_[a-z0-9]+)*)?$",
      { message: (name) => `Expected id "${name}" to be snake_case, with __ for the piece of a component` },
    ],
    "keyframes-name-pattern": null,
    "custom-property-pattern": null,
    "media-feature-range-notation": "prefix",

    // the layout of the sheets: dense, a rule to a line, a comment where it helps
    "comment-empty-line-before": null,
    "at-rule-empty-line-before": null,
    "rule-empty-line-before": null,
    "declaration-empty-line-before": null,
    "custom-property-empty-line-before": null,

    // a component's sheet holds the rules of that component only, so one selector comes back in the same file for a
    // media query, a state or a screen size, and the order of the rules is the cascade that the pictures check
    "no-duplicate-selectors": null,
    "no-descending-specificity": null,

    // writing choices, not mistakes
    "alpha-value-notation": null,
    "color-hex-length": null,
    "value-keyword-case": null,
    "length-zero-no-unit": null,
    "shorthand-property-no-redundant-values": null,
    "declaration-block-no-redundant-longhand-properties": null,
    // Safari still wants -webkit-backdrop-filter, -webkit-mask and the line-clamp group
    "property-no-vendor-prefix": null,
    "value-no-vendor-prefix": null,
  },
};
