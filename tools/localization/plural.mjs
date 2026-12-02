export const CATEGORY = /\.(zero|one|two|few|many|other)$/;

// These are the required categories in embedded-i18n-macros 0.2.0.
export const LOCALE_CATEGORIES = {
  ar: ["zero", "one", "two", "few", "many", "other"],
  cs: ["one", "few", "other"], sk: ["one", "few", "other"],
  en: ["one", "other"], de: ["one", "other"], es: ["one", "other"],
  fr: ["one", "other"], it: ["one", "other"], pt: ["one", "other"],
  ja: ["other"], zh: ["other"], ko: ["other"], th: ["other"], vi: ["other"],
  id: ["other"], ms: ["other"], lo: ["other"], my: ["other"], km: ["other"],
  hi: ["one", "other"], bn: ["one", "other"],
  pl: ["one", "few", "many", "other"],
  ru: ["one", "few", "many", "other"], uk: ["one", "few", "many", "other"],
  be: ["one", "few", "many", "other"], ro: ["one", "few", "other"],
  he: ["one", "two", "other"],
};

export const localeCategories = locale => {
  const language = locale.split("-")[0].toLowerCase();
  return LOCALE_CATEGORIES[language] || ["other"];
};

export const pluralRoot = key => {
  const match = key.match(CATEGORY);
  return match ? key.slice(0, -match[0].length) : null;
};

export const placeholders = value =>
  [...value.matchAll(/\{([A-Za-z_][A-Za-z0-9_]*)\}/g)]
    .map(match => match[1]).sort();

export const pluralPlaceholdersMatch = (source, form) => {
  const expected = placeholders(source);
  const actual = placeholders(form);
  if (JSON.stringify(expected) === JSON.stringify(actual)) return true;
  // A translation may omit {count} when the plural wording supplies the number
  // through grammar. Other placeholders must still match exactly.
  if (!expected.includes("count") || actual.includes("count")) return false;
  return JSON.stringify(expected.filter(name => name !== "count")) === JSON.stringify(actual);
};
