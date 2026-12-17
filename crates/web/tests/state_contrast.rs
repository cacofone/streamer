//! The contrast rule of the states (docs/web-component-rules.md, "States"): every border and fill of a state is a veil of
//! one colour over its parent, the same for every component, and the border must stand out of its own fill by at least
//! the floor of its state: a resting border (`--line`) from the parent, a hover border (`--outline`) from the hover fill
//! (`--hover`), a selected border (`--outline-strong`) from the selected fill (`--selected`). The floors rise from rest to
//! hover to selected. This reads `tokens.css`, blends as the browser does, and fails when a token change goes under a floor.
//! To make the whole page quieter or louder, change `--veil` in `tokens.css` and, below some point, these three numbers.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::Path;

const FLOOR_REST: f64 = 1.2;
const FLOOR_HOVER: f64 = 1.3;
const FLOOR_SELECTED: f64 = 1.55;

type Rgb = [f64; 3];

fn tokens() -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/css/tokens.css")).unwrap()
}

/// The text between `--name:` and the next `;`.
fn value<'a>(css: &'a str, name: &str) -> Option<&'a str> {
    let start = css.find(&format!("--{name}:"))? + name.len() + 3;
    Some(css[start..].split(';').next().unwrap().trim())
}

fn percent(css: &str, tone: &str) -> f64 {
    value(css, tone)
        .unwrap()
        .trim_end_matches('%')
        .parse::<f64>()
        .unwrap()
        / 100.0
}

fn hex(text: &str) -> Rgb {
    let digits = text.trim_start_matches('#');
    let channel = |i: usize| f64::from(u8::from_str_radix(&digits[i..i + 2], 16).unwrap()) / 255.0;
    [channel(0), channel(2), channel(4)]
}

/// A colour of a theme: the light block when it names it, else the dark one.
fn colour(dark: &str, light: &str, theme_is_light: bool, name: &str) -> Rgb {
    let from = if theme_is_light {
        value(light, name)
    } else {
        None
    };
    hex(from.or_else(|| value(dark, name)).unwrap())
}

/// `--name: color-mix(in oklab, var(--colour) STRENGTH, transparent)`, or `var(--other)` for the same veil: the colour's
/// name and the strength, which is `var(--veil)` or `calc(var(--veil) * k)`.
fn veil(css: &str, name: &str) -> (String, f64) {
    let text = value(css, name).unwrap();
    if let Some(other) = text
        .strip_prefix("var(--")
        .and_then(|t| t.strip_suffix(')'))
    {
        return veil(css, other);
    }
    let (colour, rest) = text[text.find("var(--").unwrap() + 6..]
        .split_once(')')
        .unwrap();
    let strength = rest.trim().trim_end_matches(", transparent)");
    let base = percent(css, "veil");
    let times = strength
        .strip_prefix("calc(var(--veil) * ")
        .map_or(1.0, |k| k.trim_end_matches(')').parse::<f64>().unwrap());
    (colour.to_string(), base * times)
}

fn over(top: Rgb, alpha: f64, under: Rgb) -> Rgb {
    [0, 1, 2].map(|i| top[i] * alpha + under[i] * (1.0 - alpha))
}

fn luminance(c: Rgb) -> f64 {
    let lin = |v: f64| {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
}

fn ratio(a: Rgb, b: Rgb) -> f64 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

#[test]
fn every_state_border_stands_out_of_its_fill_by_the_floor_and_the_steps_rise() {
    let css = tokens();
    let (dark, light) = css.split_once(":root[data-theme=\"light\"]").unwrap();
    let light = light.split('}').next().unwrap();
    for is_light in [false, true] {
        let theme = if is_light { "light" } else { "dark" };
        let get = |name: &str| colour(dark, light, is_light, name);
        let (bg, surface) = (get("bg"), get("surface"));
        let glass = over(surface, percent(&css, "glass"), bg);
        let parents = [
            ("page", bg),
            ("surface", surface),
            ("surface-2", get("surface-2")),
            ("surface-3", get("surface-3")),
            ("glass", glass),
        ];
        // a veil token: its colour and strength, blended over what is under it
        let blend = |name: &str, under: Rgb| {
            let (from, strength) = veil(&css, name);
            over(get(&from), strength, under)
        };
        for (parent_name, parent) in parents {
            let rest = ratio(blend("line", parent), parent);
            let hover_fill = blend("hover", parent);
            let hover = ratio(blend("outline", hover_fill), hover_fill);
            let selected_fill = blend("selected", parent);
            let selected = ratio(blend("outline-strong", selected_fill), selected_fill);
            let at = format!(
                "{theme}, on {parent_name}: rest {rest:.2}, hover {hover:.2}, selected {selected:.2}"
            );
            assert!(
                rest >= FLOOR_REST,
                "a resting border is under {FLOOR_REST} ({at})"
            );
            assert!(
                hover >= FLOOR_HOVER,
                "a hover border is under {FLOOR_HOVER} ({at})"
            );
            assert!(
                selected >= FLOOR_SELECTED,
                "a selected border is under {FLOOR_SELECTED} ({at})"
            );
            assert!(
                rest < hover && hover < selected,
                "the steps must rise from rest to hover to selected ({at})"
            );
        }
    }
}
