/**
 * @vitest-environment node
 *
 * Node, not jsdom: this reads the stylesheet as a file and needs no DOM; under jsdom
 * `import.meta.url` is an http URL that does not lead to the file.
 *
 * Scenarios and the attributes they check (on the text of `styles.css`):
 * 1. The page offers both colour schemes: `color-scheme` of the top-level `:root`.
 * 2. There is exactly one light-theme block: number of `@media (prefers-color-scheme: light)`
 *    blocks.
 * 3. The light theme gives every colour variable a light value and adds none: `--*` names of
 *    its `:root` against the colour variables of the top-level `:root`.
 * 4. Keyboard focus is visible everywhere, in the theme's focus colour: a top-level
 *    `:focus-visible` rule, its `outline`, `--focus` in `:root`.
 * 5. No rule hides the focus outline: every `outline` value in the stylesheet.
 * 6. The selected row of the Library is marked by more than a background colour: a top-level
 *    rule for `.library-table tbody tr[aria-selected="true"]` and its `box-shadow`.
 */
import { describe, expect, it } from "vitest";

// Not `import css from "./styles.css?raw"`: Vitest replaces every CSS module, `?raw` included,
// with an empty string unless `test.css` is switched on. And not a static `node:fs` import: the
// project has no Node type definitions, so the module is named by a value and typed here.
const NODE_FS: string = "node:fs";
const { readFileSync } = (await import(/* @vite-ignore */ NODE_FS)) as {
  readFileSync(path: URL, encoding: "utf8"): string;
};
const css = readFileSync(new URL("./styles.css", import.meta.url), "utf8");

interface Block {
  /** The selector or at-rule before `{`, whitespace collapsed. */
  prelude: string;
  /** What is between the braces. */
  body: string;
}

/** Splits CSS text into its blocks at one nesting level. Enough for this stylesheet. */
function blocks(text: string): Block[] {
  const result: Block[] = [];
  let depth = 0;
  let preludeStart = 0;
  let bodyStart = 0;
  let prelude = "";
  for (let index = 0; index < text.length; index++) {
    const char = text[index];
    if (char === "{") {
      if (depth === 0) {
        // A statement such as `@import …;` before the selector is not part of it.
        const raw = text.slice(preludeStart, index);
        prelude = raw.slice(raw.lastIndexOf(";") + 1).replace(/\s+/g, " ").trim();
        bodyStart = index + 1;
      }
      depth++;
    } else if (char === "}") {
      depth--;
      if (depth === 0) {
        result.push({ prelude, body: text.slice(bodyStart, index) });
        preludeStart = index + 1;
      }
    }
  }
  return result;
}

/** The declarations of a block body without nested blocks, by property name. */
function declarations(body: string): Map<string, string> {
  const result = new Map<string, string>();
  for (const part of body.split(";")) {
    const colon = part.indexOf(":");
    if (colon < 0) continue;
    result.set(part.slice(0, colon).trim(), part.slice(colon + 1).trim());
  }
  return result;
}

/** Every block of the stylesheet, nested ones included. */
function allBlocks(text: string): Block[] {
  return blocks(text).flatMap((block) =>
    block.body.includes("{") ? [block, ...allBlocks(block.body)] : [block],
  );
}

function variableNames(decls: Map<string, string>): string[] {
  return [...decls.keys()].filter((name) => name.startsWith("--")).sort();
}

/** A literal colour value, as opposed to `var(…)` or a length. */
const COLOUR = /^(#[0-9a-f]{3,8}|(rgba?|hsla?|hwb|lab|lch|oklab|oklch|color|color-mix)\()/i;

const stylesheet = css.replace(/\/\*[\s\S]*?\*\//g, "");
const topLevel = blocks(stylesheet);

function rootDeclarations(within: Block[], where = "at the top level"): Map<string, string> {
  const roots = within.filter((block) => block.prelude === ":root");
  expect(roots, `number of :root rules ${where}`).toHaveLength(1);
  return declarations(roots[0]!.body);
}

const LIGHT_MEDIA = /^@media \(\s*prefers-color-scheme\s*:\s*light\s*\)$/;

describe("styles.css", () => {
  it("offers both a dark and a light colour scheme", () => {
    const colorScheme = rootDeclarations(topLevel).get("color-scheme") ?? "";

    expect(colorScheme.split(/\s+/).sort()).toEqual(["dark", "light"]);
  });

  it("has exactly one light-theme block", () => {
    const light = topLevel.filter((block) => LIGHT_MEDIA.test(block.prelude));

    expect(light).toHaveLength(1);
  });

  it("gives every colour variable a light value and adds no other variable", () => {
    const dark = rootDeclarations(topLevel);
    const colourVariables = variableNames(dark).filter((name) => COLOUR.test(dark.get(name)!));
    const lightBlock = topLevel.find((block) => LIGHT_MEDIA.test(block.prelude));
    const light = variableNames(
      rootDeclarations(blocks(lightBlock?.body ?? ""), "in the light-theme block"),
    );

    expect(light).toEqual(expect.arrayContaining(colourVariables));
    expect(variableNames(dark)).toEqual(expect.arrayContaining(light));
  });

  it("shows keyboard focus everywhere with an outline in the focus colour", () => {
    const focusVisible = topLevel.filter((block) =>
      block.prelude.split(",").some((selector) => /^\*?:focus-visible$/.test(selector.trim())),
    );

    expect(variableNames(rootDeclarations(topLevel))).toContain("--focus");
    expect(focusVisible, "number of global :focus-visible rules").toHaveLength(1);
    expect(declarations(focusVisible[0]!.body).get("outline")).toMatch(/var\(--focus\)/);
  });

  it("never hides the focus outline", () => {
    // Guards the check below against passing on a stylesheet that was not read.
    const rules = allBlocks(stylesheet).length;
    expect(rules, `rules in ${stylesheet.length} characters`).toBeGreaterThan(5);
    const hiding = allBlocks(stylesheet)
      .filter((block) => !block.body.includes("{"))
      .flatMap((block) => {
        const outline = declarations(block.body).get("outline");
        return outline !== undefined && /^(none|0)(\s*!important)?$/.test(outline)
          ? [`${block.prelude} { outline: ${outline} }`]
          : [];
      });

    expect(hiding).toEqual([]);
  });

  it("marks the selected Library row with more than a background colour", () => {
    const selectedRow = topLevel.filter((block) =>
      block.prelude
        .split(",")
        .some((selector) => selector.trim() === '.library-table tbody tr[aria-selected="true"]'),
    );

    expect(selectedRow, "number of rules for the selected row").toHaveLength(1);
    const boxShadow = declarations(selectedRow[0]!.body).get("box-shadow");
    expect(boxShadow).toBeDefined();
    expect(boxShadow).not.toMatch(/^none\b/);
  });
});
