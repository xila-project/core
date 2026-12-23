/**
 * Normalize a repository localization/embedded-i18n catalog to dotted semantic keys.
 *
 * Accepts flat keys, nested JSON groups, and a mixture of both. Refuse
 * duplicate flattened keys instead of silently dropping a translation
 * during an import/export round trip.
 */
export function flattenCatalog(catalog) {
  if (
    catalog === null ||
    Array.isArray(catalog) ||
    typeof catalog !== "object"
  ) {
    throw new TypeError("expected a translation JSON object");
  }

  const translations = Object.create(null);
  function visit(node, prefix = "") {
    for (const [segment, value] of Object.entries(node)) {
      const key = prefix ? prefix + "." + segment : segment;
      if (
        value !== null &&
        !Array.isArray(value) &&
        typeof value === "object"
      ) {
        visit(value, key);
      } else {
        if (Object.hasOwn(translations, key)) {
          throw new Error("duplicate translation key: " + key);
        }
        translations[key] = value;
      }
    }
  }
  visit(catalog);
  for (const key of Object.keys(translations)) {
    const segments = key.split(".");
    for (let i = 1; i < segments.length; i++) {
      const ancestor = segments.slice(0, i).join(".");
      if (Object.hasOwn(translations, ancestor)) {
        throw new Error(
          "translation path collision: " + ancestor + " / " + key,
        );
      }
    }
  }
  return translations;
}

/**
 * Report French typography problems in one translation value.
 *
 * French uses a no-break space (U+00A0) before ":", ";", "!", "?" and "»" and
 * after "«", and typographic apostrophes. U+202F is rejected because the
 * shipped Montserrat and Unscii fonts have no glyph for it.
 *
 * A placeholder such as {arg0:?}, a backtick code span and a URL with a scheme
 * followed by // each count as one word. The rules do not apply to their
 * content.
 */
export function frenchTypographyIssues(value) {
  let text = value;
  for (let previous = ""; previous !== text;) {
    previous = text;
    text = text.replace(/\{[^{}]*\}/g, "\uE000");
  }
  // The lookbehind keeps the URL search linear on a long word.
  const prose = text
    .replace(/`[^`\r\n]*`/g, "\uE000")
    .replace(/(?<![a-z\d+.-])[a-z][a-z\d+.-]*:\/\/[^\s<>"«»`]+/gi, "x");
  const rules = [
    [
      /[ \u202f](?=[:;!?»])/,
      "use U+00A0, not a plain or narrow space, before : ; ! ? or »",
    ],
    // A letter, a digit and a few signs can follow the punctuation inside a
    // word, as in 12:30 or "a::b". A colon between two placeholders can be a
    // time separator, as in {h}:{m}, so this rule also accepts {a}:{b} in a
    // sentence.
    [
      /(?!\uE000:\uE000)[^\s;!?][:;!?](?![\p{L}\p{N}_/\\=&:-]|\.[\p{L}\p{N}])/u,
      "missing U+00A0 before : ; ! or ?",
    ],
    [/«(?!\u00a0)/, "missing U+00A0 after «"],
    [/[^\u00a0]»/, "missing U+00A0 before »"],
    [/'/, "use the typographic apostrophe ’"],
    [/"/, "use « » for quotation marks"],
    [/\u202f/, "U+202F has no glyph in the shipped fonts; use U+00A0"],
  ];
  return rules
    .filter(([pattern]) => pattern.test(prose))
    .map(([, message]) => message);
}
