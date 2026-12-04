#!/usr/bin/env node
// Records what MathJax makes of every expression in the parity corpus.
//
// Anki typesets a note field with MathJax 3.2, so MathJax is the oracle the
// Rust checks measure against: what it draws, and which commands it cannot
// resolve. The output is checked in so the test suite never needs node or the
// network.
//
//   npm install --prefix .tmp mathjax-full@3.2.2
//   MATHJAX_FULL=.tmp/package.json node scripts/mathjax-oracle.mjs
//
// Anki loads the `tex-chtml-full` bundle and enables every TeX package except
// `textmacros`, plus `noerrors` and `mathtools`:
// https://github.com/ankitects/anki/blob/main/ts/mathjax/index.ts

import {createRequire} from "node:module";
import {readFileSync, writeFileSync} from "node:fs";
import {dirname, join, resolve} from "node:path";
import {fileURLToPath} from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const require = createRequire(
    process.env.MATHJAX_FULL ?? join(process.cwd(), "package.json"),
);

// Captured before anything else is required: `tex.js` loads the base maps on
// its own, and a map registered earlier than this hook would be invisible.
const {MapHandler} = require("mathjax-full/js/input/tex/MapHandler.js");
const grabbed = [];
const register = MapHandler.register;
MapHandler.register = (map) => {
    grabbed.push(map);
    register(map);
};

const {mathjax} = require("mathjax-full/js/mathjax.js");
const {TeX} = require("mathjax-full/js/input/tex.js");
const {SVG} = require("mathjax-full/js/output/svg.js");
const {
    liteAdaptor,
} = require("mathjax-full/js/adaptors/liteAdaptor.js");
const {
    RegisterHTMLHandler,
} = require("mathjax-full/js/handlers/html.js");
const {
    AbstractMathItem,
} = require("mathjax-full/js/core/MathItem.js");
const {
    SerializedMmlVisitor,
} = require("mathjax-full/js/core/MmlTree/SerializedMmlVisitor.js");
const {AllPackages} = require("mathjax-full/js/input/tex/AllPackages.js");

const PACKAGES = AllPackages.filter((name) => name !== "textmacros");

const texDirectory = dirname(
    require.resolve("mathjax-full/js/input/tex/MapHandler.js"),
);
const {readdirSync, statSync} = require("node:fs");
for (const entry of readdirSync(texDirectory)) {
    const directory = join(texDirectory, entry);
    if (!statSync(directory).isDirectory()) {
        continue;
    }
    for (const file of readdirSync(directory)) {
        if (file.endsWith("Mappings.js")) {
            require(join(directory, file));
        }
    }
}

// Every control sequence the enabled packages define, with the character
// MathJax draws for the ones that stand for a single glyph.
const commands = {};
for (const map of grabbed) {
    if (!map.map) {
        continue;
    }
    const glyphs = ["CharacterMap", "DelimiterMap"].includes(
        map.constructor.name,
    );
    for (const [raw, value] of map.map) {
        // Only control words: a bare `=` or `#` is a character, not a command.
        // A delimiter map writes some of them with their backslash.
        const name = raw.startsWith("\\") ? raw.slice(1) : raw;
        if (!/^[A-Za-z]+$/.test(name)) {
            continue;
        }
        const glyph = glyphs && value?._char;
        const found =
            typeof glyph === "string" && [...glyph].length === 1 ? glyph : null;
        // The same name can arrive with and without its backslash; a glyph
        // from either spelling wins over none.
        commands[name] = commands[name] ?? found;
    }
}

RegisterHTMLHandler(liteAdaptor());
const input = new TeX({packages: PACKAGES});
const document = mathjax.document("", {
    InputJax: input,
    OutputJax: new SVG({fontCache: "none"}),
});
const visitor = new SerializedMmlVisitor();
class Item extends AbstractMathItem {}

const unescape = (text) =>
    text
        .replace(/&#x([0-9a-fA-F]+);/g, (_, code) =>
            String.fromCodePoint(Number.parseInt(code, 16)),
        )
        .replace(/&#(\d+);/g, (_, code) =>
            String.fromCodePoint(Number.parseInt(code, 10)),
        )
        .replace(/&lt;/g, "<")
        .replace(/&gt;/g, ">")
        .replace(/&quot;/g, '"')
        .replace(/&amp;/g, "&");

// The characters a reader sees drawn, taken from the MathML leaves.
const drawnText = (mml) => {
    const leaves = [...mml.matchAll(/<(mi|mn|mo|mtext)\b[^>]*>(.*?)<\/\1>/gs)];
    return unescape(leaves.map((leaf) => leaf[2]).join(""));
};

const inspect = (source) => {
    const item = new Item(source, input, false);
    item.compile(document);
    const mml = visitor.visitTree(item.root);
    const error = mml.match(/data-mjx-error="([^"]*)"/);
    const undefinedCommands = [
        ...mml.matchAll(/<mtext mathcolor="red">([^<]*)<\/mtext>/g),
    ].map((match) => unescape(match[1]).trim());
    return {
        ok: !error && undefinedCommands.length === 0,
        error: error ? unescape(error[1]) : null,
        undefined: undefinedCommands,
        text: drawnText(mml),
    };
};

const corpus = JSON.parse(
    readFileSync(join(root, "crates/math/tests/parity/corpus.json"), "utf8"),
);
// The body of every stored math span in a field, which is what MathJax typesets.
const bodies = (field) => {
    const found = [];
    const pattern = /\\\(([\s\S]*?)\\\)|\\\[([\s\S]*?)\\\]/g;
    for (const match of field.matchAll(pattern)) {
        found.push(match[1] ?? match[2]);
    }
    return found;
};

const expressions = {};
for (const [group, sources] of Object.entries(corpus.groups)) {
    for (const source of sources) {
        if (expressions[source]) {
            throw new Error(`${group}: ${source} appears twice`);
        }
        expressions[source] = inspect(source);
    }
}
// LaTeX Ranki generates from Typst has to be typeset by MathJax too, or the
// same note would look different in Anki.
for (const stored of Object.values(corpus.typst ?? {})) {
    for (const converted of bodies(stored)) {
        if (!expressions[converted]) {
            expressions[converted] = inspect(converted);
        }
    }
}

const output = {
    about:
        "Generated by scripts/mathjax-oracle.mjs. Do not edit by hand. " +
        "`text` is the characters MathJax draws, `undefined` the commands it " +
        "could not resolve, and `error` the parse error it reported.",
    mathjax: require("mathjax-full/package.json").version,
    packages: PACKAGES,
    commands,
    expressions,
};
writeFileSync(
    join(root, "crates/math/tests/parity/mathjax.json"),
    `${JSON.stringify(output, null, 2)}\n`,
);

// The shipped table: every control word MathJax draws as one character. Cards
// show math as a picture, but a field read as plain text (a browse row, a typed
// answer) needs the same character, and LaTeX the in-app renderer cannot parse
// is drawn as this character instead.
const glyphTable = Object.entries(commands)
    .filter(([name, glyph]) => glyph && /^[A-Za-z]+$/.test(name))
    .sort(([left], [right]) => left.localeCompare(right, "en"))
    .map(([name, glyph]) => `${name}\t${glyph}`)
    .join("\n");
writeFileSync(
    join(root, "crates/math/src/glyphs.tsv"),
    `# MathJax 3.2 glyph per command, generated by scripts/mathjax-oracle.mjs.\n` +
        `# Do not edit by hand. Parsed by crates/math/src/glyphs.rs.\n` +
        `${glyphTable}\n`,
);

const entries = Object.entries(expressions);
const failed = entries.filter(([, value]) => !value.ok);
const glyphs = Object.values(commands).filter(Boolean).length;
console.log(
    `${entries.length} expressions, ${failed.length} that MathJax rejects, ` +
        `${Object.keys(commands).length} commands, ${glyphs} with a glyph`,
);
for (const [source, value] of failed) {
    const reason = value.error
        ? `error: ${value.error}`
        : `undefined: ${value.undefined.join(", ")}`;
    console.log(`  ${source}  ${reason}`);
}
