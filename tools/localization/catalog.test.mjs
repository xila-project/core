import { localeCategories, pluralPlaceholdersMatch, pluralRoot } from "./plural.mjs";
import assert from "node:assert/strict";
import { test } from "node:test";
import { readdirSync, readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { flattenCatalog, frenchTypographyIssues } from "./catalog.mjs";

const ROOT = fileURLToPath(new URL("../../", import.meta.url));
const KEY = /^[a-z][a-z0-9_]*(\.[a-z][a-z0-9_]*)+$/;

function findCatalogs(directory, results = []) {
  for (const entry of readdirSync(directory, { withFileTypes: true })) {
    if (
      !entry.isDirectory() ||
      ["target", "node_modules", ".git"].includes(entry.name)
    )
      continue;
    const child = path.join(directory, entry.name);
    if (entry.name === "locales") {
      for (const file of readdirSync(child).filter((name) =>
        name.endsWith(".json"),
      )) {
        results.push(path.join(child, file));
      }
    } else {
      findCatalogs(child, results);
    }
  }
  return results;
}

function inflate(flat) {
  const nested = {};
  for (const [key, value] of Object.entries(flat)) {
    const segments = key.split(".");
    let node = nested;
    for (const segment of segments.slice(0, -1)) {
      node = node[segment] ??= {};
    }
    node[segments.at(-1)] = value;
  }
  return nested;
}

test("flat, nested and mixed catalogs resolve to the same dotted keys", () => {
  const mixed = {
    menu: { actions: { save: "Save" }, "actions.cancel": "Cancel" },
    "menu.title": "Menu",
    items: { one: "One item", other: "{count} items" },
  };
  assert.deepEqual(
    { ...flattenCatalog(mixed) },
    {
      "menu.actions.save": "Save",
      "menu.actions.cancel": "Cancel",
      "menu.title": "Menu",
      "items.one": "One item",
      "items.other": "{count} items",
    },
  );
});

test("rejects ambiguous keys which Tolgee could silently merge", () => {
  assert.throws(
    () => flattenCatalog({ a: { b: "first" }, "a.b": "second" }),
    /duplicate translation key/,
  );
  assert.throws(
    () => flattenCatalog({ a: "parent", "a.b": "child" }),
    /translation path collision/,
  );
  assert.throws(() => flattenCatalog([]), /expected a translation JSON object/);
});

test("all Xila locale files are nested and round-trip without changing messages", () => {
  const catalogs = ["libraries", "subsystems", "drivers"].flatMap((directory) =>
    findCatalogs(path.join(ROOT, directory)),
  );
  assert.ok(
    catalogs.length >= 81,
    "expected at least 9 Core namespaces with 9 locales each",
  );
  const unconverted = new Set();
  for (const file of catalogs) {
    const nested = JSON.parse(readFileSync(file, "utf8"));
    const dotted = flattenCatalog(nested);
    if (Object.keys(dotted).length === 0) {
      // Bootsplash intentionally has eight empty catalogs and no translations.
      assert.match(file, /[/\\]libraries[/\\]bootsplash[/\\]locales[/\\]/);
      continue;
    }
    for (const [key, value] of Object.entries(dotted)) {
      assert.match(key, KEY, file + ": nonsemantic translation key");
      assert.equal(
        typeof value,
        "string",
        file + ": non-string translation: " + key,
      );
    }
    function visit(node) {
      for (const [key, value] of Object.entries(node)) {
        if (key.includes(".")) unconverted.add(path.relative(ROOT, file));
        if (value && typeof value === "object" && !Array.isArray(value))
          visit(value);
      }
    }
    visit(nested);
    if (!unconverted.has(path.relative(ROOT, file))) {
      assert.deepEqual(
        inflate(dotted),
        nested,
        file + ": catalog not lossless",
      );
    }
  }
  assert.deepEqual([...unconverted].sort(), [], "Remaining flat catalogs");
});

test("French typography accepts no-break spaces, ’ and « » and skips placeholders", () => {
  for (const value of [
    "Erreur\u00a0: {arg0}",
    "Alarme\u00a0! ",
    "Répéter\u00a0; aucun",
    "Impossible de résoudre «\u00a0{arg1}\u00a0»",
    "Erreur\u00a0: {arg0:?}",
    "Il est 12:30 sur http://exemple.fr",
    "Durée\u00a0: {count, plural, one {# s} other {# s : x}}",
    "Vérifier l’état",
  ]) {
    assert.deepEqual(frenchTypographyIssues(value), [], value);
  }
});

test("French typography rejects plain spaces, missing spaces and straight apostrophes", () => {
  for (const value of [
    "Erreur : {arg0}",
    "Erreur: {arg0}",
    "Erreur\u202f: {arg0}",
    "Alarme ! ",
    "Répéter ; aucun",
    "«{arg1}»",
    "« {arg1} »",
    "L'erreur",
    'Dit "oui"',
    "Quoi\u202f?",
  ]) {
    assert.notDeepEqual(frenchTypographyIssues(value), [], value);
  }
});

test("French typography checks punctuation before placeholders and in punctuation groups", () => {
  for (const value of ["Erreur:{arg0}", "Quoi?!", "{arg0}!"]) {
    assert.ok(
      frenchTypographyIssues(value).some((issue) =>
        issue.startsWith("missing"),
      ),
      value,
    );
  }
  for (const value of [
    "Erreur\u00a0:{arg0}",
    "Quoi\u00a0?!",
    "{h}:{m}",
    "12:30",
  ]) {
    assert.deepEqual(frenchTypographyIssues(value), [], value);
  }
});

test("French typography skips straight quotes inside backtick code spans", () => {
  assert.deepEqual(frenchTypographyIssues(`Exécuter \`echo 'x' "y"\``), []);
  assert.notDeepEqual(frenchTypographyIssues(`L'exemple \`echo 'x' \``), []);
  assert.notDeepEqual(
    frenchTypographyIssues('Exécuter "echo" puis `echo "x"`'),
    [],
  );
});

test("French typography treats a backtick code span as one word", () => {
  assert.deepEqual(frenchTypographyIssues("Utilisez `key: value`"), []);
  assert.deepEqual(frenchTypographyIssues("Exécuter `echo quoi? ici`"), []);
  // The punctuation after a span follows the French rules.
  assert.notDeepEqual(frenchTypographyIssues("Exécuter `echo`: ici"), []);
  // An unclosed backtick does not start a span.
  assert.notDeepEqual(frenchTypographyIssues("Utilisez `key: value"), []);
});

test("French typography checks punctuation before closing punctuation", () => {
  for (const value of [
    "(facultatif?)",
    "[oui/non?]",
    "Vraiment?, dit-il",
    "Quoi?.",
    "Voir\u00a0: ici!)",
    // A raw marker character counts as a placeholder.
    "Erreur\uE000?",
  ]) {
    assert.ok(
      frenchTypographyIssues(value).some((issue) =>
        issue.startsWith("missing"),
      ),
      value,
    );
  }
  for (const value of [
    "{h}:{m}:{s}",
    "std::fs",
    "C:\\dossier",
    "page.php?nom=a",
    "(facultatif\u00a0?)",
  ]) {
    assert.deepEqual(frenchTypographyIssues(value), [], value);
  }
});

test("French typography stays linear on a long word", () => {
  const start = performance.now();
  frenchTypographyIssues("a.".repeat(50000));
  assert.ok(performance.now() - start < 500);
});

test("French typography skips URLs and checks the surrounding prose", () => {
  assert.deepEqual(frenchTypographyIssues("Voir https://xila.dev/?"), []);
  assert.deepEqual(
    frenchTypographyIssues("Voir «\u00a0https://xila.dev/a'b;\u00a0»"),
    [],
  );
  assert.notDeepEqual(frenchTypographyIssues("Voir: https://xila.dev/?"), []);
  assert.notDeepEqual(frenchTypographyIssues("Voir https://xila.dev/? !"), []);
});

test("checks locale plural categories and plural placeholders", () => {
  assert.deepEqual(localeCategories("fr"), ["one", "other"]);
  assert.deepEqual(localeCategories("pl"), ["one", "few", "many", "other"]);
  assert.equal(pluralRoot("errors.other"), "errors");
  assert.equal(pluralPlaceholdersMatch("{count} files", "files"), true);
  assert.equal(pluralPlaceholdersMatch("{count} files", "{n} files"), false);
});
